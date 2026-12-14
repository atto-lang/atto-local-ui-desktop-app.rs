//! Exact-binary local integration lane. Unix only until named-pipe identity is qualified.
#![cfg(unix)]
use std::{fs,io::{BufRead,BufReader,Write},os::unix::{fs::PermissionsExt,net::UnixStream},path::Path,process::{Child,Command,Stdio},thread,time::{Duration,Instant}};
use serde_json::{json,Value};

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) { let _=self.0.kill(); let _=self.0.wait(); }
}

fn connect(path:&Path)->UnixStream {
    let deadline=Instant::now()+Duration::from_secs(10);
    loop {
        match UnixStream::connect(path) {
            Ok(s)=> {s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();s.set_write_timeout(Some(Duration::from_secs(5))).unwrap();return s;}
            Err(e) if Instant::now()>=deadline=>panic!("local test endpoint not available: {e}"),
            Err(_)=>thread::sleep(Duration::from_millis(25)),
        }
    }
}

#[test]
fn daemon_delivers_registry_snapshot_and_separates_producer() {
    let dir=tempfile::Builder::new().prefix("atto-ipc-").tempdir_in("/tmp").unwrap();
    fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
    let log=dir.path().join("events.jsonl");
    let db=dir.path().join("events.sqlite");
    let subscriber=dir.path().join("s.sock");
    let producer=dir.path().join("p.sock");
    fs::write(&log,"").unwrap();
    let sub_token=uuid::Uuid::new_v4().simple().to_string();
    let prod_token=uuid::Uuid::new_v4().simple().to_string();
    let _child=Daemon(Command::new(env!("CARGO_BIN_EXE_atto-locald"))
        .env("ATTO_LOCALD_LOG",&log).env("ATTO_LOCALD_DB",&db)
        .env("ATTO_LOCALD_SOCKET",&subscriber).env("ATTO_LOCALD_PRODUCER_SOCKET",&producer)
        .env("ATTO_LOCALD_TOKEN",&sub_token).env("ATTO_LOCALD_PRODUCER_TOKEN",&prod_token)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().unwrap());
    let mut client=connect(&subscriber);
    client.write_all(sub_token.as_bytes()).unwrap();
    client.write_all(&0u64.to_be_bytes()).unwrap();
    let mut reader=BufReader::new(client);
    let mut line=String::new();
    reader.read_line(&mut line).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["type"],"process_snapshot");
    // All six backend labels use the same consumer contract; no actual guest producer claim.
    let mut f=fs::OpenOptions::new().append(true).open(&log).unwrap();
    for (i,backend) in ["java","llvm","rs","wasm","net","forge"].iter().enumerate() {
        let e=json!({"v":1,"instance":format!("fixture-{i}"),"pid":123,"seq":1,"timestamp_ms":100,
            "kind":"lifecycle","data":{"phase":"start","identity":{"boot_id":"fixture-foreign-boot","pid_namespace":"fixture-foreign-namespace","start_ticks":1},"app":format!("app-{i}"),"backend":backend}});
        writeln!(f,"{e}").unwrap();
    }
    f.flush().unwrap();
    let mut hint=connect(&producer);
    hint.write_all(prod_token.as_bytes()).unwrap();
    hint.write_all(&[1]).unwrap();
    let mut ack=String::new();
    BufReader::new(hint).read_line(&mut ack).unwrap();
    assert_eq!(ack,"HINT\n");
    let deadline=Instant::now()+Duration::from_secs(10);
    loop {
        assert!(Instant::now()<deadline,"registry snapshot missing");
        line.clear();
        assert!(reader.read_line(&mut line).unwrap()>0);
        let frame:Value=serde_json::from_str(&line).unwrap();
        if frame["type"]=="process_snapshot" && frame["rows"].as_array().unwrap().len()==6 {
            assert_eq!(frame["truncated"],false);
            assert!(frame["rows"].as_array().unwrap().iter().all(|r|r["status"]=="unknown"));
            break;
        }
    }
    // A producer capability must never authenticate to the subscriber.
    let mut rejected=connect(&subscriber);
    rejected.write_all(prod_token.as_bytes()).unwrap();
    rejected.write_all(&0u64.to_be_bytes()).unwrap();
    let mut denied=String::new();
    match BufReader::new(rejected).read_line(&mut denied) {
        Ok(0)=>{}, Err(e) if matches!(e.kind(),std::io::ErrorKind::ConnectionReset|std::io::ErrorKind::BrokenPipe)=>{},
        other=>panic!("subscriber did not reject producer: {other:?}"),
    }
}


fn start_daemon(log:&Path, db:&Path, socket:&Path, token:&str)->Daemon {
    Daemon(Command::new(env!("CARGO_BIN_EXE_atto-locald"))
        .env("ATTO_LOCALD_LOG",log).env("ATTO_LOCALD_DB",db)
        .env("ATTO_LOCALD_SOCKET",socket).env("ATTO_LOCALD_TOKEN",token)
        .env_remove("ATTO_LOCALD_PRODUCER_SOCKET").env_remove("ATTO_LOCALD_PRODUCER_TOKEN")
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().unwrap())
}
fn v1_connect(socket:&Path, token:&str, expected:uuid::Uuid, after:u64)->BufReader<UnixStream> {
    let mut stream=connect(socket);
    stream.write_all(token.as_bytes()).unwrap();
    stream.write_all(&u64::MAX.to_be_bytes()).unwrap();
    stream.write_all(expected.as_bytes()).unwrap();
    stream.write_all(&after.to_be_bytes()).unwrap();
    BufReader::new(stream)
}
fn next_frame(reader:&mut BufReader<UnixStream>)->Value {
    let mut line=String::new();
    assert!(reader.read_line(&mut line).unwrap()>0,"unexpected disconnect");
    serde_json::from_str(&line).unwrap()
}
fn assert_v1_rows(reader:&mut BufReader<UnixStream>, epoch:&str, ids:&[&str]) {
    for id in ids {
        let deadline=Instant::now()+Duration::from_secs(10);
        loop {
            assert!(Instant::now()<deadline,"missing v1 event");
            let frame=next_frame(reader);
            assert_eq!(frame["incarnation"],epoch);
            if frame.get("id").is_some() {
                assert_eq!(frame["id"],*id);
                break;
            }
        }
    }
}
#[test]
fn v1_restart_resume_and_new_database_reset() {
    let dir=tempfile::Builder::new().prefix("atto-v1-").tempdir_in("/tmp").unwrap();
    fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
    let log=dir.path().join("events.jsonl");
    let db=dir.path().join("events.sqlite");
    let other=dir.path().join("new.sqlite");
    fs::write(&log,"invalid\ninvalid\n").unwrap();
    let token=uuid::Uuid::new_v4().simple().to_string();
    let s1=dir.path().join("s1.sock");
    let epoch;
    {
        let _daemon=start_daemon(&log,&db,&s1,&token);
        let mut client=v1_connect(&s1,&token,uuid::Uuid::nil(),0);
        let hello=next_frame(&mut client);
        assert_eq!(hello["type"],"replay_hello");
        assert_eq!(hello["protocol"],1);
        assert_eq!(hello["after"],"0");
        epoch=hello["incarnation"].as_str().unwrap().to_owned();
        assert_v1_rows(&mut client,&epoch,&["1","2"]);
    }
    let saved=uuid::Uuid::parse_str(&epoch).unwrap();
    let s2=dir.path().join("s2.sock");
    {
        let _daemon=start_daemon(&log,&db,&s2,&token);
        let mut client=v1_connect(&s2,&token,saved,1);
        let hello=next_frame(&mut client);
        assert_eq!(hello["incarnation"],epoch);
        assert_eq!(hello["after"],"1");
        assert_v1_rows(&mut client,&epoch,&["2"]);
        let mut invalid=v1_connect(&s2,&token,saved,3);
        let mut line=String::new();
        match invalid.read_line(&mut line) {
            Ok(0)=>{}, Err(e) if matches!(e.kind(),std::io::ErrorKind::ConnectionReset|std::io::ErrorKind::BrokenPipe)=>{},
            other=>panic!("future cursor not rejected: {other:?}"),
        }
    }
    let s3=dir.path().join("s3.sock");
    let _daemon=start_daemon(&log,&other,&s3,&token);
    let mut client=v1_connect(&s3,&token,saved,2);
    let hello=next_frame(&mut client);
    assert_eq!(hello["after"],"0");
    let new_epoch=hello["incarnation"].as_str().unwrap();
    assert_ne!(new_epoch,epoch);
    assert_v1_rows(&mut client,new_epoch,&["1","2"]);
}


#[test]
fn second_daemon_cannot_own_same_database_at_another_socket() {
    let dir=tempfile::Builder::new().prefix("atto-lease-").tempdir_in("/tmp").unwrap();
    fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
    let log=dir.path().join("events.jsonl");
    let db=dir.path().join("events.sqlite");
    fs::write(&log,"invalid\n").unwrap();
    let token=uuid::Uuid::new_v4().simple().to_string();
    let s1=dir.path().join("s1.sock");
    let s2=dir.path().join("s2.sock");
    {
        let _first=start_daemon(&log,&db,&s1,&token);
        let mut client=v1_connect(&s1,&token,uuid::Uuid::nil(),0);
        assert_eq!(next_frame(&mut client)["type"],"replay_hello");
        let mut second=start_daemon(&log,&db,&s2,&token);
        let deadline=Instant::now()+Duration::from_secs(10);
        loop {
            if let Some(status)=second.0.try_wait().unwrap() {
                assert!(!status.success(),"second daemon unexpectedly succeeded");
                break;
            }
            assert!(Instant::now()<deadline,"second daemon did not reject writer collision");
            thread::sleep(Duration::from_millis(25));
        }
        assert!(!s2.exists(),"second daemon bound a socket before acquiring lease");
    }
    // The first daemon was killed by the fixture; the kernel must release its lease.
    let _third=start_daemon(&log,&db,&s2,&token);
    let mut client=v1_connect(&s2,&token,uuid::Uuid::nil(),0);
    assert_eq!(next_frame(&mut client)["type"],"replay_hello");
}


#[test]
fn daemon_starts_before_first_producer() {
    let dir=tempfile::Builder::new().prefix("atto-empty-").tempdir_in("/tmp").unwrap();
    fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
    let spool=dir.path().join("spool");
    fs::create_dir(&spool).unwrap();
    let db=dir.path().join("events.sqlite");
    let socket=dir.path().join("s.sock");
    let token=uuid::Uuid::new_v4().simple().to_string();
    let _daemon=start_daemon(&spool,&db,&socket,&token);
    let mut client=v1_connect(&socket,&token,uuid::Uuid::nil(),0);
    let hello=next_frame(&mut client);
    assert_eq!(hello["type"],"replay_hello");
    let epoch=hello["incarnation"].as_str().unwrap();
    let snapshot=next_frame(&mut client);
    assert_eq!(snapshot["type"],"process_snapshot");
    assert!(snapshot["rows"].as_array().unwrap().is_empty());
    fs::write(spool.join("first.jsonl"),"invalid\n").unwrap();
    assert_v1_rows(&mut client,epoch,&["1"]);
}


#[test]
fn managed_discovery_survives_daemon_crash_without_socket_unlink() {
    let dir=tempfile::Builder::new().prefix("atto-gen-").tempdir_in("/tmp").unwrap();
    fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
    let runtime=dir.path().join("run");
    fs::create_dir(&runtime).unwrap();
    fs::set_permissions(&runtime,fs::Permissions::from_mode(0o700)).unwrap();
    let spool=dir.path().join("spool");
    fs::create_dir(&spool).unwrap();
    let db=dir.path().join("events.sqlite");
    let token=uuid::Uuid::new_v4().simple().to_string();
    let spawn=|| Daemon(Command::new(env!("CARGO_BIN_EXE_atto-locald"))
        .env("ATTO_LOCALD_LOG",&spool).env("ATTO_LOCALD_DB",&db)
        .env("ATTO_LOCALD_RUNTIME_DIR",&runtime).env("ATTO_LOCALD_TOKEN",&token)
        .env_remove("ATTO_LOCALD_SOCKET").env_remove("ATTO_LOCALD_PRODUCER_SOCKET")
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().unwrap());
    let wait_for=|previous: Option<&Path>| {
        let deadline=Instant::now()+Duration::from_secs(10);
        loop {
            if let Ok(path)=atto_local_ui::discovery::resolve(&runtime) {
                let path=std::path::PathBuf::from(path);
                if previous != Some(path.as_path()) { break path; }
            }
            assert!(Instant::now()<deadline,"discovery publication missing");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let first=spawn();
    let old=wait_for(None);
    let mut subscriber=v1_connect(&old,&token,uuid::Uuid::nil(),0);
    let epoch=next_frame(&mut subscriber)["incarnation"].as_str().unwrap().to_owned();
    let mut competing=spawn();
    let deadline=Instant::now()+Duration::from_secs(10);
    loop {
        if let Some(status)=competing.0.try_wait().unwrap() { assert!(!status.success()); break; }
        assert!(Instant::now()<deadline,"profile competitor did not exit");
        thread::sleep(Duration::from_millis(25));
    }
    drop(subscriber);
    drop(first);
    assert!(old.exists());
    let _next=spawn();
    let new=wait_for(Some(&old));
    let mut subscriber=v1_connect(&new,&token,uuid::Uuid::nil(),0);
    assert_eq!(next_frame(&mut subscriber)["incarnation"],epoch);
    assert!(old.exists());
}


#[test]
fn capture_client_restart_and_epoch_archive() {
    let dir=tempfile::Builder::new().prefix("atto-capture-").tempdir_in("/tmp").unwrap();
    fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
    let log=dir.path().join("events.jsonl");
    let db=dir.path().join("events.sqlite");
    let other=dir.path().join("other.sqlite");
    let capture=dir.path().join("capture.sqlite");
    let token=uuid::Uuid::new_v4().simple().to_string();
    let s1=dir.path().join("s1.sock");
    let s2=dir.path().join("s2.sock");
    fs::write(&log,"invalid\ninvalid\n").unwrap();
    let spawn_capture=|socket:&Path| {
        drop(connect(socket)); // wait for the listener to be bound
        Daemon(Command::new(env!("CARGO_BIN_EXE_atto-local-listen"))
            .env("ATTO_LOCALD_SOCKET",socket).env("ATTO_LOCALD_TOKEN",&token)
            .env("ATTO_LOCALD_CHECKPOINT_DB",&capture)
            .env_remove("ATTO_LOCALD_AFTER").env_remove("ATTO_LOCALD_INCARNATION")
            .env_remove("ATTO_LOCALD_RUNTIME_DIR")
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().unwrap())
    };
    let wait_capture=|child:&mut Daemon,after:i64,total:i64|->String {
        let deadline=Instant::now()+Duration::from_secs(15);
        loop {
            assert!(child.0.try_wait().unwrap().is_none(),"capture exited early");
            if let Ok(mut conn)=rusqlite::Connection::open_with_flags(&capture,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) {
                conn.busy_timeout(Duration::from_millis(100)).unwrap();
                if let Ok(tx)=conn.transaction() {
                    let state=tx.query_row("SELECT incarnation,after_id FROM capture_state WHERE singleton=1",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)));
                    let count=tx.query_row("SELECT count(*) FROM capture_events",[],|r|r.get::<_,i64>(0));
                    if let (Ok((epoch,cursor)),Ok(rows))=(state,count) {
                        if cursor==after && rows==total { return epoch; }
                    }
                };
            }
            assert!(Instant::now()<deadline,"capture did not reach expected committed prefix");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let daemon=start_daemon(&log,&db,&s1,&token);
    let mut first=spawn_capture(&s1);
    let epoch=wait_capture(&mut first,2,2);
    drop(first); // SIGKILL the actual listener; durable cursor survives
    fs::OpenOptions::new().append(true).open(&log).unwrap().write_all(b"invalid\n").unwrap();
    let mut second=spawn_capture(&s1);
    assert_eq!(wait_capture(&mut second,3,3),epoch);
    drop(second);
    drop(daemon);
    let _other_daemon=start_daemon(&log,&other,&s2,&token);
    let mut third=spawn_capture(&s2);
    assert_ne!(wait_capture(&mut third,3,6),epoch);
}


#[test]
fn durable_managed_capture_reconnects_after_daemon_generation_restart() {
    let dir=tempfile::Builder::new().prefix("atto-reconnect-").tempdir_in("/tmp").unwrap();
    fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
    let runtime=dir.path().join("run");
    fs::create_dir(&runtime).unwrap();
    fs::set_permissions(&runtime,fs::Permissions::from_mode(0o700)).unwrap();
    let spool=dir.path().join("spool");
    fs::create_dir(&spool).unwrap();
    fs::set_permissions(&spool,fs::Permissions::from_mode(0o700)).unwrap();
    let db=dir.path().join("events.sqlite");
    let checkpoint=dir.path().join("capture.sqlite");
    let token=uuid::Uuid::new_v4().simple().to_string();
    let spawn_daemon=|| Daemon(Command::new(env!("CARGO_BIN_EXE_atto-locald"))
        .env("ATTO_LOCALD_LOG",&spool).env("ATTO_LOCALD_DB",&db)
        .env("ATTO_LOCALD_RUNTIME_DIR",&runtime).env("ATTO_LOCALD_TOKEN",&token)
        .env_remove("ATTO_LOCALD_SOCKET").env_remove("ATTO_LOCALD_PRODUCER_SOCKET")
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().unwrap());
    let mut listener=Daemon(Command::new(env!("CARGO_BIN_EXE_atto-local-listen"))
        .env("ATTO_LOCALD_RUNTIME_DIR",&runtime).env("ATTO_LOCALD_TOKEN",&token)
        .env("ATTO_LOCALD_CHECKPOINT_DB",&checkpoint).env("ATTO_LOCALD_RECONNECT_ATTEMPTS","25")
        .env_remove("ATTO_LOCALD_SOCKET").env_remove("ATTO_LOCALD_AFTER").env_remove("ATTO_LOCALD_INCARNATION")
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().unwrap());
    let wait=|child:&mut Daemon,after:i64|->String {
        let deadline=Instant::now()+Duration::from_secs(20);
        loop {
            assert!(child.0.try_wait().unwrap().is_none(),"reconnect listener exited");
            if let Ok(conn)=rusqlite::Connection::open_with_flags(&checkpoint,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) {
                conn.busy_timeout(Duration::from_millis(100)).unwrap();
                if let Ok((epoch,cursor,count))=conn.query_row(
                    "SELECT incarnation,after_id,(SELECT count(*) FROM capture_events) FROM capture_state WHERE singleton=1",[],
                    |r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?))) {
                    if cursor==after && count==after { return epoch; }
                }
            }
            assert!(Instant::now()<deadline,"missing durable checkpoint");
            thread::sleep(Duration::from_millis(25));
        }
    };
    let daemon=spawn_daemon();
    let segment=spool.join("one.jsonl");
    fs::write(&segment,"invalid\n").unwrap();
    fs::set_permissions(&segment,fs::Permissions::from_mode(0o600)).unwrap();
    let epoch=wait(&mut listener,1);
    drop(daemon);
    thread::sleep(Duration::from_millis(250));
    let _next=spawn_daemon();
    let segment=spool.join("two.jsonl");
    fs::write(&segment,"invalid\n").unwrap();
    fs::set_permissions(&segment,fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(wait(&mut listener,2),epoch);
}


#[test]
fn token_file_authenticates_both_binaries_and_rejects_conflicting_sources() {
    use std::os::unix::fs::OpenOptionsExt;
    let dir=tempfile::Builder::new().prefix("at-cap-").tempdir_in("/tmp").unwrap();
    fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
    let log=dir.path().join("events.jsonl");
    let db=dir.path().join("events.sqlite");
    let socket=dir.path().join("s.sock");
    let checkpoint=dir.path().join("capture.sqlite");
    let token_path=dir.path().join("token");
    let token=uuid::Uuid::new_v4().simple().to_string();
    writeln!(fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&token_path).unwrap(),"{token}").unwrap();
    fs::write(&log,"invalid\n").unwrap();
    let command=|binary:&str| {
        let mut c=Command::new(binary);
        for (key,_) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ATTO_LOCALD_"){c.env_remove(key);}
        }
        c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit());
        c
    };
    let daemon_command=|| {
        let mut c=command(env!("CARGO_BIN_EXE_atto-locald"));
        c.env("ATTO_LOCALD_LOG",&log).env("ATTO_LOCALD_DB",&db)
            .env("ATTO_LOCALD_SOCKET",&socket).arg("--token-file").arg(&token_path);
        c
    };
    let mut conflicting=Daemon(daemon_command().env("ATTO_LOCALD_TOKEN",&token).spawn().unwrap());
    let deadline=Instant::now()+Duration::from_secs(5);
    loop {
        if let Some(status)=conflicting.0.try_wait().unwrap(){assert!(!status.success());break;}
        assert!(Instant::now()<deadline,"conflicting capability sources accepted");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!socket.exists());
    assert!(!db.exists());
    let _daemon=Daemon(daemon_command().spawn().unwrap());
    drop(connect(&socket));
    let mut listener=Daemon(command(env!("CARGO_BIN_EXE_atto-local-listen"))
        .env("ATTO_LOCALD_SOCKET",&socket).env("ATTO_LOCALD_TOKEN_FILE",&token_path)
        .env("ATTO_LOCALD_CHECKPOINT_DB",&checkpoint).spawn().unwrap());
    let deadline=Instant::now()+Duration::from_secs(10);
    loop {
        assert!(listener.0.try_wait().unwrap().is_none(),"listener exited before capture");
        if let Ok(conn)=rusqlite::Connection::open_with_flags(&checkpoint,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY){
            if let Ok((cursor,count))=conn.query_row("SELECT after_id,(SELECT count(*) FROM capture_events) FROM capture_state WHERE singleton=1",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))){
                if (cursor,count)==(1,1){break;}
            }
        }
        assert!(Instant::now()<deadline,"token-file authentication did not capture event");
        thread::sleep(Duration::from_millis(25));
    }
}
