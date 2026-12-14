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
