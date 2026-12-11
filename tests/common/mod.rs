use std::process::Command;

pub fn ein() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ein"))
}
