use std::time::Duration;

/// A duration for a person to read, in whole seconds, without the units that are nothing.
#[must_use]
pub fn in_words(duration: Duration) -> String {
    let seconds = duration.as_secs();
    let parts: Vec<String> = [
        (seconds / 86_400, "d"),
        (seconds / 3_600 % 24, "h"),
        (seconds / 60 % 60, "m"),
        (seconds % 60, "s"),
    ]
    .into_iter()
    .filter(|(amount, _)| *amount > 0)
    .map(|(amount, unit)| format!("{amount}{unit}"))
    .collect();
    if parts.is_empty() {
        "0s".into()
    } else {
        parts.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_units_that_are_nothing_are_left_out() {
        for (milliseconds, words) in [
            (999, "0s"),
            (59_999, "59s"),
            (60_000, "1m"),
            (5_403_000, "1h 30m 3s"),
            (266_400_000, "3d 2h"),
        ] {
            assert_eq!(in_words(Duration::from_millis(milliseconds)), words);
        }
    }
}
