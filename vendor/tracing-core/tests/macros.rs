use tracing_core::{
    callsite::Callsite,
    metadata,
    metadata::{Kind, Level, Metadata},
    subscriber::Interest,
};

struct RedactionCallsite;

impl Callsite for RedactionCallsite {
    fn set_interest(&self, _: Interest) {}

    fn metadata(&self) -> &Metadata<'_> {
        &REDACTION_METADATA
    }
}

static REDACTION_CALLSITE: RedactionCallsite = RedactionCallsite;
static REDACTION_METADATA: Metadata<'static> = metadata! {
    name: "diagnostics",
    target: "semantic",
    level: Level::INFO,
    fields: &[],
    callsite: &REDACTION_CALLSITE,
    kind: Kind::SPAN,
};

macro_rules! location_metadata {
    ($prefix:literal, $kind:expr) => {
        metadata! {
            name: concat!($prefix, " ", file!(), ":", line!()),
            target: module_path!(),
            level: Level::INFO,
            fields: &[],
            callsite: &REDACTION_CALLSITE,
            kind: $kind,
        }
    };
}

mod nested {
    use super::*;

    pub fn metadata() -> [Metadata<'static>; 3] {
        [
            location_metadata!("event", Kind::EVENT),
            location_metadata!("enabled", Kind::HINT),
            location_metadata!("event", Kind::SPAN),
        ]
    }
}

#[test]
fn automatic_names_and_targets_follow_build_mode() {
    let [event, hint, span] = nested::metadata();

    if cfg!(aiden_shipping) {
        assert_eq!(event.name(), "event");
        assert_eq!(hint.name(), "enabled");
        assert_eq!(event.target(), env!("CARGO_CRATE_NAME"));
    } else {
        assert!(event.name().starts_with(concat!("event ", file!(), ":")));
        assert!(hint.name().starts_with(concat!("enabled ", file!(), ":")));
        assert_eq!(event.target(), concat!(module_path!(), "::nested"));
    }
    // Even a path-shaped span name is application-supplied, not automatic.
    assert!(span.name().starts_with(concat!("event ", file!(), ":")));
    assert_eq!(REDACTION_METADATA.name(), "diagnostics");
    assert_eq!(REDACTION_METADATA.target(), "semantic");
}

#[test]
fn explicit_event_names_are_not_prefix_redacted() {
    let explicit = metadata! {
        name: "event received",
        target: "queue::ingress",
        level: Level::INFO,
        fields: &[],
        callsite: &REDACTION_CALLSITE,
        kind: Kind::EVENT,
    };
    assert_eq!(explicit.name(), "event received");
    assert_eq!(explicit.target(), "queue::ingress");
    for name in [
        "event processed",
        "event elsewhere.rs:42",
        "event source.rs:0042",
        "event source.rs:420",
        "event source.rs:42 trailing",
        "enabled source.rs:42",
    ] {
        let metadata = Metadata::new(
            name,
            "queue",
            Level::INFO,
            Some("source.rs"),
            Some(42),
            Some("application::queue"),
            tracing_core::field::FieldSet::new(
                &[],
                tracing_core::identify_callsite!(&REDACTION_CALLSITE),
            ),
            Kind::EVENT,
        );
        assert_eq!(metadata.name(), name);
        assert_eq!(metadata.target(), "queue");
    }
}

#[test]
fn constructor_redacts_exact_automatic_names_without_macro() {
    for (name, line) in [
        ("event source.rs:0", 0),
        ("event source.rs:42", 42),
        ("event source.rs:4294967295", u32::MAX),
    ] {
        let metadata = Metadata::new(
            name,
            "queue",
            Level::INFO,
            Some("source.rs"),
            Some(line),
            Some("application::queue"),
            tracing_core::field::FieldSet::new(
                &[],
                tracing_core::identify_callsite!(&REDACTION_CALLSITE),
            ),
            Kind::EVENT,
        );
        if cfg!(aiden_shipping) {
            assert_eq!(metadata.name(), "event");
            assert_eq!(metadata.file(), None);
            assert_eq!(metadata.line(), None);
            assert_eq!(metadata.module_path(), None);
        } else {
            assert_eq!(metadata.name(), name);
            assert_eq!(metadata.file(), Some("source.rs"));
            assert_eq!(metadata.line(), Some(line));
            assert_eq!(metadata.module_path(), Some("application::queue"));
        }
    }
}
