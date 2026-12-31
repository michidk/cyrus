//! Random tracing is isolated from concurrent callsite registration by other RNG tests.
use cyrus_game::random::EngineRandom;

#[test]
fn draw_trace_identifies_consumers_through_bounded_and_masked_calls() {
    use bevy::log::tracing::{Event, Subscriber, field::Visit, subscriber::with_default};
    use bevy::log::tracing_subscriber::{Layer, Registry, layer::SubscriberExt};
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Fields(BTreeMap<String, String>);
    impl Visit for Fields {
        fn record_debug(
            &mut self,
            field: &bevy::log::tracing::field::Field,
            value: &dyn std::fmt::Debug,
        ) {
            self.0.insert(field.name().into(), format!("{value:?}"));
        }
    }
    struct Draws(Arc<Mutex<Vec<Fields>>>);
    impl<S: Subscriber> Layer<S> for Draws {
        fn on_event(
            &self,
            event: &Event<'_>,
            _: bevy::log::tracing_subscriber::layer::Context<'_, S>,
        ) {
            if event.metadata().target() == "cyrus_game::random" {
                let mut fields = Fields::default();
                event.record(&mut fields);
                self.0.lock().unwrap().push(fields);
            }
        }
    }
    let draws = Arc::new(Mutex::new(Vec::new()));
    let locations = with_default(Registry::default().with(Draws(draws.clone())), || {
        let mut random = EngineRandom::default();
        let direct = line!() + 1;
        random.draw();
        let bounded = line!() + 1;
        random.rnd(3).unwrap();
        let masked = line!() + 1;
        random.quick_rnd(7);
        assert!(random.rnd(0).is_err());
        assert_eq!(random.state(), 662824084);
        [direct, bounded, masked]
    });
    let draws = draws.lock().unwrap();
    assert_eq!(
        draws.len(),
        3,
        "invalid bounds must not draw or emit a draw"
    );
    for ((draw, line), (previous, next)) in draws.iter().zip(locations).zip([
        (1u32, 1103527590u32),
        (1103527590, 2524885223),
        (2524885223, 662824084),
    ]) {
        assert_eq!(draw.0["file"], format!("{:?}", file!()));
        assert_eq!(draw.0["line"], line.to_string());
        assert_eq!(draw.0["previous"], previous.to_string());
        assert_eq!(draw.0["next"], next.to_string());
    }
}
