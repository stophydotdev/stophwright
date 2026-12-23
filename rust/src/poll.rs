use std::thread;
use std::time::{Duration, Instant};

use crate::error::{Error, ErrorKind, Result};

pub(crate) fn until<T>(
    limit: Duration,
    every: Duration,
    check: impl FnMut() -> Option<T>,
) -> Option<T> {
    paced(limit, (every, every), check)
}

fn paced<T>(
    limit: Duration,
    (first, most): (Duration, Duration),
    mut check: impl FnMut() -> Option<T>,
) -> Option<T> {
    let mut every = first;
    let deadline = Instant::now().checked_add(limit);
    loop {
        if let Some(value) = check() {
            return Some(value);
        }
        let left = deadline.map_or(every, |deadline| {
            deadline.saturating_duration_since(Instant::now())
        });
        if left.is_zero() {
            return None;
        }
        thread::sleep(every.min(left));
        every = every.saturating_mul(2).min(most);
    }
}

pub(crate) fn wait<T>(
    limit: Duration,
    every: Duration,
    what: &str,
    mut check: impl FnMut() -> Result<Option<T>>,
) -> Result<T> {
    until(limit, every, || check().transpose())
        .unwrap_or_else(|| Err(Error::maybe_ran(ErrorKind::Timeout, what)))
}

pub(crate) fn soon<T>(
    limit: Duration,
    most: Duration,
    what: &str,
    mut check: impl FnMut() -> Result<Option<T>>,
) -> Result<T> {
    let pace = (Duration::from_millis(1), most);
    paced(limit, pace, || check().transpose())
        .unwrap_or_else(|| Err(Error::maybe_ran(ErrorKind::Timeout, what)))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{until, wait};
    use crate::error::{Error, ErrorKind};

    #[test]
    fn checks_until_a_value_a_failure_or_the_limit() {
        let ms = Duration::from_millis;
        let mut asked = 0;
        let mut third = || {
            asked += 1;
            (asked == 3).then_some(asked)
        };
        assert_eq!(until(ms(5000), ms(1), &mut third), Some(3));
        let started = Instant::now();
        assert_eq!(until(ms(30), ms(5), || None::<()>), None);
        assert!(started.elapsed() >= ms(30));

        let late = wait(ms(0), ms(1000), "the page", || Ok(None::<()>)).unwrap_err();
        let late = (late.code, late.ran, late.message.as_str());
        assert_eq!(late, (ErrorKind::Timeout, true, "the page"));
        let gone = || Err::<Option<()>, _>(Error::new(ErrorKind::NotFound, "gone"));
        assert_eq!(
            wait(ms(5000), ms(1), "x", gone).unwrap_err().code,
            ErrorKind::NotFound
        );
    }
}
