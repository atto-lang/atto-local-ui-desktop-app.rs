//! Wire-level fault injection for the real reconnecting listener. Unix only.
#![cfg(unix)]
use std::{fs::{self,OpenOptions},io::{Read,Write},os::unix::{fs::{PermissionsExt,OpenOptionsExt},net::{UnixListener,UnixStream}},path::PathBuf,process::{Child,Command,Stdio},thread,time::{Duration,Instant}};
use serde_json::json;
use uuid::Uuid;
struct ChildGuard(Child);
impl Drop for ChildGuard { fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();} }

struct Fixture {
    _dir: tempfile::TempDir, root:PathBuf, db:PathBuf, token:String,
    listener:UnixListener, epoch:Uuid,
}
impl Fixture {
    fn new()->Self {
        let dir=tempfile::Builder::new().prefix("at-rf-").tempdir_in("/tmp").unwrap();
        fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
        let root=dir.path().join("run");
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root,fs::Permissions::from_mode(0o700)).unwrap();
        let root=root.canonicalize().unwrap();
        let id=Uuid::new_v4();
        let socket=root.join(format!("d-{}.sock",id.simple()));
        let listener=UnixListener::bind(socket).unwrap();
        listener.set_nonblocking(true).unwrap();
        writeln!(OpenOptions::new().write(true).create_new(true).mode(0o600)
            .open(root.join("current")).unwrap(),"{}",id.simple()).unwrap();
        let db=dir.path().join("capture.sqlite");
        Self{_dir:dir,root,db,token:Uuid::new_v4().simple().to_string(),listener,epoch:Uuid::new_v4()}
    }
    fn spawn(&self)->ChildGuard {
        let mut c=Command::new(env!("CARGO_BIN_EXE_atto-local-listen"));
        for (key,_) in std::env::vars_os() {
            if key.to_string_lossy().starts_with("ATTO_LOCALD_"){c.env_remove(key);}
        }
        ChildGuard(c.env("ATTO_LOCALD_RUNTIME_DIR",&self.root)
            .env("ATTO_LOCALD_CHECKPOINT_DB",&self.db).env("ATTO_LOCALD_TOKEN",&self.token)
            .env("ATTO_LOCALD_RECONNECT_ATTEMPTS","5")
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::inherit()).spawn().unwrap())
    }
    fn accept(&self,child:&mut ChildGuard,epoch:Uuid,after:u64)->UnixStream{
        let deadline=Instant::now()+Duration::from_secs(10);
        let mut s=loop{
            match self.listener.accept(){
                Ok((s,_))=>break s,
                Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>{
                    assert!(child.0.try_wait().unwrap().is_none(),"listener exited early");
                    assert!(Instant::now()<deadline,"connection missing");
                    thread::sleep(Duration::from_millis(20));
                }
                Err(e)=>panic!("accept: {e}"),
            }
        };
        s.set_nonblocking(false).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        s.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut hello=[0u8;64];
        s.read_exact(&mut hello).unwrap();
        assert_eq!(&hello[..32],self.token.as_bytes());
        assert_eq!(&hello[32..40],&u64::MAX.to_be_bytes());
        assert_eq!(&hello[40..56],epoch.as_bytes());
        assert_eq!(&hello[56..],&after.to_be_bytes());
        s
    }
    fn welcome(&self,s:&mut UnixStream,after:u64){
        writeln!(s,"{}",json!({"type":"replay_hello","protocol":1,"incarnation":self.epoch.simple().to_string(),"after":after.to_string()})).unwrap();
    }
    fn event(&self,id:u64)->String{
        json!({"incarnation":self.epoch.simple().to_string(),"id":id.to_string(),"record":{"type":"rejected","reason":"fixture"}}).to_string()
    }
    fn wait_cursor(&self,child:&mut ChildGuard,after:i64){
        let deadline=Instant::now()+Duration::from_secs(10);
        loop{
            assert!(child.0.try_wait().unwrap().is_none(),"listener exited before commit");
            if let Ok(c)=rusqlite::Connection::open_with_flags(&self.db,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY){
                if let Ok((cursor,count))=c.query_row("SELECT after_id,(SELECT count(*) FROM capture_events) FROM capture_state WHERE singleton=1",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))){
                    if cursor==after&&count==after{return;}
                }
            }
            assert!(Instant::now()<deadline,"committed prefix absent");
            thread::sleep(Duration::from_millis(20));
        }
    }
    fn assert_fatal(&self,child:&mut ChildGuard){
        let deadline=Instant::now()+Duration::from_secs(5);
        loop{
            if let Some(status)=child.0.try_wait().unwrap(){assert!(!status.success());break;}
            match self.listener.accept(){
                Err(e) if e.kind()==std::io::ErrorKind::WouldBlock=>{},
                Ok(_)=>panic!("fatal condition incorrectly retried"),
                Err(e)=>panic!("accept: {e}"),
            }
            assert!(Instant::now()<deadline,"fatal condition did not terminate");
            thread::sleep(Duration::from_millis(20));
        }
        assert!(matches!(self.listener.accept(),Err(e) if e.kind()==std::io::ErrorKind::WouldBlock));
    }
}
#[test]
fn prewelcome_eof_is_fatal_not_retryable(){
    let f=Fixture::new();let mut child=f.spawn();
    drop(f.accept(&mut child,Uuid::nil(),0));
    f.assert_fatal(&mut child);
}
#[test]
fn bad_postwelcome_frame_is_fatal_without_advancing_cursor(){
    let f=Fixture::new();let mut child=f.spawn();
    let mut s=f.accept(&mut child,Uuid::nil(),0);
    f.welcome(&mut s,0);
    writeln!(s,"{}",f.event(1)).unwrap();
    f.wait_cursor(&mut child,1);
    writeln!(s,"{}",f.event(3)).unwrap();
    f.assert_fatal(&mut child);
    let c=rusqlite::Connection::open_with_flags(&f.db,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let (cursor,count)=c.query_row("SELECT after_id,(SELECT count(*) FROM capture_events) FROM capture_state WHERE singleton=1",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).unwrap();
    assert_eq!((cursor,count),(1,1));
}
#[test]
fn partial_frame_is_discarded_and_resume_uses_committed_prefix(){
    let f=Fixture::new();let mut child=f.spawn();
    let mut first=f.accept(&mut child,Uuid::nil(),0);
    f.welcome(&mut first,0);
    writeln!(first,"{}",f.event(1)).unwrap();
    f.wait_cursor(&mut child,1);
    let next=f.event(2);
    first.write_all(&next.as_bytes()[..next.len()/2]).unwrap();
    drop(first);
    let mut second=f.accept(&mut child,f.epoch,1);
    f.welcome(&mut second,1);
    writeln!(second,"{next}").unwrap();
    f.wait_cursor(&mut child,2);
}
