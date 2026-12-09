#[cfg(test)]
mod adapter_class_tests {
    use crate::indirect::tests::tests_adapter_class;

    /// With no switch set the harness answers today's skip: software is what
    /// `new()` asks, hardware is `on(false)`.
    #[test]
    fn an_unset_switch_keeps_the_skip() {
        assert_eq!(tests_adapter_class(true, None), Some(true));
        assert_eq!(tests_adapter_class(false, None), Some(false));
        assert_eq!(tests_adapter_class(true, Some(true)), Some(true));
    }

    #[test]
    fn a_chosen_class_is_what_either_switch_asks_for() {
        assert_eq!(tests_adapter_class(false, Some(false)), Some(false));
        assert_eq!(tests_adapter_class(true, Some(false)), None);
        assert_eq!(tests_adapter_class(true, Some(true)), Some(true));
        assert_eq!(tests_adapter_class(false, Some(true)), None);
    }

    /// A machine without the class asked for skips, so a strict run's count
    /// of skips says whether it ran that leg at all.
    #[test]
    fn a_strict_run_skips_where_the_class_is_missing() {
        for software in [true, false] {
            for strict in [None, Some(false), Some(true)] {
                let class = tests_adapter_class(software, strict);
                assert!(
                    class.is_none() == matches!(strict, Some(want) if want != software),
                    "software={software} strict={strict:?} class={class:?}"
                );
            }
        }
    }
}
