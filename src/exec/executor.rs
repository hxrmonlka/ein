use crate::exec::request::CommandRequest;
use crate::exec::result::ExecutionReport;

pub trait Executor {
    fn run(&self, request: &CommandRequest) -> ExecutionReport;
}
