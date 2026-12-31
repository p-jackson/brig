use std::io::{self, IsTerminal, Write};
use std::os::fd::AsFd;

use rustix::termios::{OptionalActions, Termios, tcgetattr, tcsetattr};

const SAVE_THE_CURSOR: &str = "\x1b7";
const LEAVE_THE_ALTERNATE_SCREEN: &str = "\x1b[?1049l";
const SHOW_THE_CURSOR: &str = "\x1b[?25h";
const REPORT_NO_MOUSE: &str = "\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l";
const REPORT_NO_FOCUS: &str = "\x1b[?1004l";
const MARK_NO_PASTE: &str = "\x1b[?2004l";

pub struct Terminal {
    modes: Option<Termios>,
}

impl Terminal {
    pub fn save() -> Self {
        Self::save_of(io::stdin())
    }

    pub fn restore(&self) {
        let stdout = io::stdout();
        if stdout.is_terminal() {
            self.restore_to(io::stdin(), stdout);
        } else {
            self.restore_to(io::stdin(), io::sink());
        }
    }

    pub fn is_gone(&self) -> bool {
        self.modes.is_some() && tcgetattr(io::stdin()).is_err()
    }

    fn save_of(input: impl AsFd) -> Self {
        Self {
            modes: tcgetattr(input).ok(),
        }
    }

    fn restore_to(&self, input: impl AsFd, mut output: impl Write) {
        let _ = output
            .write_all(put_back().as_bytes())
            .and_then(|()| output.flush());
        if let Some(modes) = &self.modes {
            let _ = tcsetattr(input, OptionalActions::Flush, modes);
        }
    }
}

fn put_back() -> String {
    [
        SAVE_THE_CURSOR,
        LEAVE_THE_ALTERNATE_SCREEN,
        SHOW_THE_CURSOR,
        REPORT_NO_MOUSE,
        REPORT_NO_FOCUS,
        MARK_NO_PASTE,
    ]
    .concat()
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::io::Read;
    use std::thread::yield_now;

    use rustix::fs::{Mode, OFlags, open};
    use rustix::io::ioctl_fionread;
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use rustix::termios::LocalModes;

    use super::*;

    #[test]
    fn a_terminal_gets_its_modes_and_its_main_screen_back_and_loses_what_was_typed() {
        let mut screen = File::from(openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY).unwrap());
        grantpt(&screen).unwrap();
        unlockpt(&screen).unwrap();
        let name = ptsname(&screen, Vec::new()).unwrap();
        let flags = OFlags::RDWR | OFlags::NOCTTY;
        let mut program = File::from(open(name, flags, Mode::empty()).unwrap());
        let terminal = Terminal::save_of(&program);

        let mut raw = tcgetattr(&program).unwrap();
        raw.make_raw();
        tcsetattr(&program, OptionalActions::Now, &raw).unwrap();
        screen.write_all(b"a stray reply\n").unwrap();
        while ioctl_fionread(&program).unwrap() == 0 {
            yield_now();
        }
        let output = program.try_clone().unwrap();
        terminal.restore_to(&program, output);

        let modes = tcgetattr(&program).unwrap().local_modes;
        assert!(modes.contains(LocalModes::ISIG | LocalModes::ICANON | LocalModes::ECHO));
        let mut shown = vec![0; put_back().len()];
        screen.read_exact(&mut shown).unwrap();
        assert_eq!(shown, put_back().as_bytes());
        screen.write_all(b"ls\n").unwrap();
        let mut typed = [0; 16];
        let length = program.read(&mut typed).unwrap();
        assert_eq!(&typed[..length], b"ls\n");
    }
}
