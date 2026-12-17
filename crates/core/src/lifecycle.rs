//! Transition rules have no dependency on the user session or on a live service.
//! The caller persists a transition before dispatching the associated systemd job.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transition {
    Wait,
    DispatchStart,
    DispatchStop,
    ScheduleStart,
    StopOnTimeout,
    Applied,
    Interrupted,
    Failed(&'static str),
}

#[derive(Debug, Default)]
pub struct Observation<'a> {
    pub stage: &'a str,
    pub recovering: bool,
    pub expired: bool,
    pub unit_stopped: bool,
    pub group_empty: bool,
    pub port_free: bool,
    pub needs_start: bool,
    pub new_invocation: bool,
    pub ready: bool,
    pub failed: bool,
    pub limited: bool,
}

pub fn transition(o: &Observation<'_>) -> Transition {
    use Transition::*;
    match o.stage {
        // Recovery cannot tell whether an external action was dispatched. Never replay it.
        "start" | "stop" if o.recovering => Interrupted,
        "stop" => DispatchStop,
        "start" => DispatchStart,
        "stopping" | "timeout-stop" => {
            if o.unit_stopped && o.group_empty {
                if o.stage == "timeout-stop" {
                    Failed("READY_TIMEOUT")
                } else if !o.port_free {
                    Failed("PORT_NOT_RELEASED")
                } else if !o.needs_start {
                    Applied
                } else if o.recovering {
                    Interrupted
                } else {
                    ScheduleStart
                }
            } else if o.expired {
                Failed("STOP_TIMEOUT")
            } else {
                Wait
            }
        }
        "starting" if o.ready && o.new_invocation => Applied,
        "starting" if o.unit_stopped && o.failed => Failed(if o.limited {
            "START_LIMIT"
        } else {
            "START_FAILED"
        }),
        "starting" if o.unit_stopped && o.recovering => Interrupted,
        "starting" if o.expired => StopOnTimeout,
        "starting" => Wait,
        _ => Failed("INVALID_STAGE"),
    }
}

#[cfg(test)]
mod tests {
    use super::{transition, Observation, Transition::*};

    #[test]
    fn stop_then_start_only_after_complete_release() {
        let mut o = Observation {
            stage: "stop",
            needs_start: true,
            ..Default::default()
        };
        assert_eq!(transition(&o), DispatchStop);
        o.stage = "stopping";
        o.unit_stopped = true;
        assert_eq!(transition(&o), Wait);
        o.group_empty = true;
        assert_eq!(transition(&o), Failed("PORT_NOT_RELEASED"));
        o.port_free = true;
        assert_eq!(transition(&o), ScheduleStart);
        o.stage = "start";
        assert_eq!(transition(&o), DispatchStart);
        o.stage = "starting";
        o.unit_stopped = false;
        o.ready = true;
        assert_eq!(transition(&o), Wait);
        o.new_invocation = true;
        assert_eq!(transition(&o), Applied);
    }

    #[test]
    fn stop_without_target_never_starts_an_engine() {
        let mut o = Observation {
            stage: "stopping",
            unit_stopped: true,
            group_empty: true,
            port_free: true,
            ..Default::default()
        };
        assert_eq!(transition(&o), Applied);
        o.group_empty = false;
        o.expired = true;
        assert_eq!(transition(&o), Failed("STOP_TIMEOUT"));
    }

    #[test]
    fn restarting_controller_cannot_replay_jobs() {
        for stage in ["stop", "start", "stopping", "starting"] {
            let o = Observation {
                stage,
                recovering: true,
                unit_stopped: true,
                needs_start: true,
                port_free: true,
                group_empty: true,
                ..Default::default()
            };
            assert_eq!(transition(&o), Interrupted);
        }
    }

    #[test]
    fn recover_active_job_and_late_success() {
        let mut o = Observation {
            stage: "starting",
            recovering: true,
            new_invocation: true,
            ..Default::default()
        };
        assert_eq!(transition(&o), Wait);
        o.ready = true;
        assert_eq!(transition(&o), Applied);
    }

    #[test]
    fn timeout_is_a_stop_barrier() {
        let mut o = Observation {
            stage: "starting",
            expired: true,
            needs_start: true,
            ..Default::default()
        };
        assert_eq!(transition(&o), StopOnTimeout);
        o.stage = "timeout-stop";
        o.expired = false;
        o.ready = true;
        o.new_invocation = true;
        assert_eq!(transition(&o), Wait);
        o.unit_stopped = true;
        o.group_empty = true;
        assert_eq!(transition(&o), Failed("READY_TIMEOUT"));
    }

    #[test]
    fn distinguish_retry_from_final_failure() {
        let mut o = Observation {
            stage: "starting",
            failed: true,
            ..Default::default()
        };
        assert_eq!(transition(&o), Wait);
        o.unit_stopped = true;
        assert_eq!(transition(&o), Failed("START_FAILED"));
        o.limited = true;
        assert_eq!(transition(&o), Failed("START_LIMIT"));
    }
}
