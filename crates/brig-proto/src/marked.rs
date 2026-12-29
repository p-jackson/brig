use std::fmt::Write;

/// What sets a Worker's text apart in the text output of a program.
///
/// A program makes one each time it runs. The text was written before that, so it cannot hold the
/// line that closes it.
#[derive(Debug, Clone)]
pub struct Mark(String);

impl Mark {
    /// The mark made of these bits, which must come from the operating system's random source.
    #[must_use]
    pub fn from_random_bits(bits: [u8; 16]) -> Self {
        Self(format!("{:032x}", u128::from_be_bytes(bits)))
    }

    /// The text between an opening and a closing line that name the Worker that wrote it. It ends
    /// in a newline.
    #[must_use]
    pub fn around(&self, worker: &str, text: &str) -> String {
        let Self(mark) = self;
        let mut block = format!("--- begin text by Worker {worker}, {mark} ---\n{text}");
        if !text.ends_with('\n') {
            block.push('\n');
        }
        let _ = writeln!(block, "--- end text by Worker {worker}, {mark} ---");
        block
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_lines_carry_the_worker_and_the_whole_random_value() {
        let mut bits = [0; 16];
        bits[15] = 0xab;
        let mark = Mark::from_random_bits(bits);
        let random = format!("{}ab", "0".repeat(30));
        for text in ["One\n\tTwo", "One\n\tTwo\n"] {
            assert_eq!(
                mark.around("ada", text),
                format!(
                    "--- begin text by Worker ada, {random} ---\n\
                     One\n\tTwo\n\
                     --- end text by Worker ada, {random} ---\n"
                )
            );
        }
    }
}
