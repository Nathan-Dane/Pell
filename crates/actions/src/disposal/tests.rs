use super::*;
use std::thread::ThreadId;
use std::time::Duration;

const WAIT: Duration = Duration::from_secs(5);

struct Probe {
    started: SyncSender<ThreadId>,
    resume: Option<Receiver<()>>,
}

impl Drop for Probe {
    fn drop(&mut self) {
        let _ = self.started.try_send(thread::current().id());
        if let Some(resume) = &self.resume {
            resume.recv_timeout(WAIT).expect("resume destruction");
        }
    }
}

#[test]
fn charge_until_cancelled_or_destroyed() -> io::Result<()> {
    let (supervisor, lane) = Supervisor::new(2)?;
    let other = lane.clone();
    let first = lane.try_reserve().expect("first");
    let cancelled = other.try_reserve().expect("second");
    assert!(lane.try_reserve().is_none());
    drop(cancelled);
    let second = lane.try_reserve().expect("cancelled slot");
    let (started, events) = sync_channel(2);
    let (resume, gate) = sync_channel(1);
    first.submit(Probe {
        started: started.clone(),
        resume: Some(gate),
    });
    let worker = events.recv_timeout(WAIT).expect("first drop");
    assert_ne!(worker, thread::current().id());
    second.submit(Probe {
        started,
        resume: None,
    });
    assert!(other.try_reserve().is_none());
    resume.send(()).expect("release first");
    assert_eq!(events.recv_timeout(WAIT).expect("second drop"), worker);
    let last = other.try_reserve().expect("first slot returned");
    supervisor.stop();
    drop(last);
    assert!(lane.try_reserve().is_none());
    drop((lane, other));
    supervisor.join()
}

#[test]
fn supervisor_recovers_queued_and_parked_work() -> io::Result<()> {
    for park in [false, true] {
        let (exit, gate) = sync_channel(1);
        let (supervisor, lane) = Supervisor::start(1, move |inbox| {
            gate.recv_timeout(WAIT).expect("exit signal");
            if park {
                assert!(inbox.receive());
                panic!("worker failed after receive");
            }
        })?;
        let (started, events) = sync_channel(1);
        lane.try_reserve().expect("slot").submit(Probe {
            started,
            resume: None,
        });
        drop(lane);
        exit.send(()).expect("release worker");
        let disposer = events.recv_timeout(WAIT).expect("recovered drop");
        assert_ne!(disposer, thread::current().id());
        assert_eq!(
            disposer,
            supervisor.handle.as_ref().expect("handle").thread().id()
        );
        supervisor.join()?;
    }
    Ok(())
}

#[test]
fn detached_shutdown_honors_live_ticket() -> io::Result<()> {
    let (supervisor, lane) = Supervisor::new(2)?;
    let ticket = lane.try_reserve().expect("slot");
    drop(supervisor);
    assert!(lane.try_reserve().is_none());
    drop(lane);
    let (started, events) = sync_channel(1);
    ticket.submit(Probe {
        started,
        resume: None,
    });
    assert_ne!(
        events.recv_timeout(WAIT).expect("late drop"),
        thread::current().id()
    );
    Ok(())
}

#[test]
fn uncertain_destruction_stays_charged_and_closes_admission() -> io::Result<()> {
    struct Fault(Option<SyncSender<()>>);
    impl Drop for Fault {
        fn drop(&mut self) {
            let done = self.0.as_ref().expect("destructor failed");
            let _ = done.try_send(());
        }
    }

    let (supervisor, lane) = Supervisor::new(3)?;
    let (done, drained) = sync_channel(1);
    let free = lane.free.clone();
    let first = lane.try_reserve().expect("first");
    let last = lane.try_reserve().expect("last");
    first.submit(Fault(None));
    last.submit(Fault(Some(done)));
    drained.recv_timeout(WAIT).expect("second drop");
    assert!(lane.try_reserve().is_none());
    drop(lane);
    assert!(supervisor.join().is_err());
    assert_eq!(free.load(Relaxed), CLOSED | 2);
    Ok(())
}
