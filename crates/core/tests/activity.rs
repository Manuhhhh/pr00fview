use pr00fview_core::domain::activity::{Activity, may_start};

#[test]
fn a_run_starts_only_with_all_its_inputs_and_nothing_else_in_progress() {
    assert!(may_start(true, None, Activity::Idle));
    assert!(!may_start(true, None, Activity::Saving));
    assert!(!may_start(true, None, Activity::Verifying));
    assert!(!may_start(true, None, Activity::Executing));
    assert!(!may_start(true, Some("x"), Activity::Idle));
    assert!(!may_start(false, None, Activity::Idle));
}

#[test]
fn only_an_idle_activity_can_start_another() {
    let all = [Activity::Saving, Activity::Verifying, Activity::Executing];
    for first in all {
        let mut activity = Activity::Idle;
        assert!(activity.start(first));
        for next in all {
            assert!(!activity.start(next), "{first:?} then {next:?}");
            assert_eq!(activity, first);
        }
    }
}
