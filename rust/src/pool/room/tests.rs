use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use super::Admission;

#[test]
fn reads_past_the_cpu_slots_wait_and_time_out_saying_why() {
    let room = Admission::with_slots(2, 0, 0);
    let soon = || Instant::now() + Duration::from_millis(300);
    let first = room.enter(soon()).unwrap();
    let _second = room.enter(soon()).unwrap();
    let third = room.enter(soon()).err().unwrap();
    assert!(third.to_string().contains("no CPU slot"), "{third}");
    drop(first);
    room.enter(soon()).unwrap();
    assert_eq!(room.reading(), 1);
}

#[test]
fn a_finished_read_gives_its_memory_reservation_back_at_once() {
    let room = Admission::with_slots(4, 1 << 20, 0);
    let soon = || Instant::now() + Duration::from_millis(300);
    let kept = room.enter(soon()).unwrap();
    drop(room.enter(soon()).unwrap());
    drop(room.enter(soon()).unwrap());
    assert_eq!(room.warming(), 1);
    drop(kept);
    assert_eq!(room.warming(), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn work_whose_memory_outlasts_it_waits_for_room_even_alone() {
    let full = Admission::with_slots(3, 0, u64::MAX);
    let soon = || Instant::now() + Duration::from_millis(300);
    drop(full.enter(soon()).unwrap());
    let started = Instant::now();
    let refused = full
        .enter_or_busy(Instant::now() + Duration::from_secs(20))
        .err()
        .unwrap();
    assert_eq!(refused.code, crate::error::ErrorKind::Busy, "{refused}");
    assert!(refused.to_string().contains("no memory"), "{refused}");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(full.reading(), 0);
}

#[test]
fn a_read_past_its_deadline_is_not_admitted_even_with_room() {
    let room = Admission::with_slots(3, 0, 0);
    let past = Instant::now()
        .checked_sub(Duration::from_millis(1))
        .unwrap();
    let late = room.enter(past).err().unwrap();
    assert_eq!(late.code, crate::error::ErrorKind::Timeout, "{late}");
    assert_eq!(room.reading(), 0);
}

#[test]
fn reads_go_in_the_order_they_came() {
    let room = Admission::with_slots(1, 0, 0);
    let order = Mutex::new(Vec::new());
    let soon = || Instant::now() + Duration::from_secs(5);
    let read = &|turn| {
        let _admitted = room.enter(soon()).unwrap();
        order.lock().unwrap().push(turn);
    };
    let wait_for_a_queue_of = |length| {
        let (limit, every) = (Duration::from_secs(5), Duration::from_millis(1));
        crate::poll::until(limit, every, || (room.waiting() == length).then_some(()));
    };
    let first = room.enter(soon()).unwrap();
    thread::scope(|scope| {
        for turn in 0..8 {
            scope.spawn(move || read(turn));
            wait_for_a_queue_of(turn + 1);
        }
        drop(first);
    });
    assert_eq!(order.into_inner().unwrap(), (0..8).collect::<Vec<_>>());
}
