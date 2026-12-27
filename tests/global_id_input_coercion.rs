use std::sync::{Arc, Mutex};

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::schema::Value;
use laravel_lighthouse::{
    Context, DataSource, GraphQL, Lighthouse, Mutation, MutationOutput, Request, Result, Row, ScalarCodec, Variables,
};
use serde_json::{Value as Json, json};

const V: &str = "VGFnOjc=";
const N: &str = "VGFnOjk=";
const EXACT: &str = "VGFnOjAwNw==";
const INVALID: &str = "%%%invalid_global_id%%%";

struct NoData;

impl DataSource for NoData {
    fn select(&self, _: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        panic!("input preparation must not read a database")
    }

    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Json, Json)>>> {
        panic!("input preparation must not aggregate a database")
    }

    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        panic!("input preparation must not mutate a database")
    }
}

#[derive(Clone, Copy)]
enum Codec {
    Off,
    Identity,
    ArrayDomain,
}

#[derive(Debug, PartialEq)]
enum Event {
    Parse(Value),
    Resolve(Json),
    Serialize(Json),
    Handler(Json),
}

#[derive(Debug)]
struct Observation {
    response: Json,
    events: Vec<Event>,
}

struct Harness {
    graphql: GraphQL,
    codec: Codec,
    handler: bool,
    events: Arc<Mutex<Vec<Event>>>,
}

impl Harness {
    fn new(codec: Codec, global: bool, handler: bool) -> Self {
        let events = Arc::new(Mutex::new(Vec::new()));
        let resolved = Arc::clone(&events);
        let decoded = Arc::clone(&events);
        let handled = Arc::clone(&events);
        let ty = if handler { "_" } else { "Envelope" };
        let global_id = if global { "@globalId(decode: ID)" } else { "" };
        let custom = if handler {
            "@whereConditions(handler: \"KeepWire\")"
        } else {
            ""
        };
        let mut lighthouse = Lighthouse::new()
            .schema_sdl(format!(
                r#"
                scalar Tag
                scalar Mixed
                input Envelope {{
                    strings: [String]
                    rows: [[String]]
                    tags: [Tag] @trim @convertEmptyStringsToNull
                    matrix: [[Tag]]
                    child: Envelope
                    id: ID @globalId(decode: ID)
                    text: String @trim @convertEmptyStringsToNull
                    opaque: Mixed
                }}
                input WhereConditions {{
                    strings: [String]
                    rows: [[String]]
                    tags: [Tag] @trim @convertEmptyStringsToNull
                    matrix: [[Tag]]
                    child: WhereConditions
                    id: ID @globalId(decode: ID)
                    text: String @trim @convertEmptyStringsToNull
                    opaque: Mixed
                }}
                type Query {{
                    inspect(input: {ty} {global_id} {custom}): Mixed @field(resolver: "Inspect")
                    decode(
                        id: ID @globalId(decode: ID)
                        exact: ID @globalId(decode: ID)
                        kind: ID @globalId(decode: TYPE)
                        pair: ID @globalId
                        invalid: ID @globalId(decode: ID)
                        many: [ID] @globalId(decode: ID)
                        matrix: [[ID]] @globalId(decode: ID)
                    ): Mixed @field(resolver: "Decode")
                    sibling: Int! @field(resolver: "Sibling")
                }}
                "#
            ))
            .resolver("Inspect", move |info| {
                let args = json!(info.args);
                resolved.lock().unwrap().push(Event::Resolve(args.clone()));
                async move { Ok(args) }
            })
            .resolver("Decode", move |info| {
                let args = json!(info.args);
                decoded.lock().unwrap().push(Event::Resolve(args.clone()));
                async move { Ok(args) }
            })
            .resolver("Sibling", |_| async { Ok(json!(1)) })
            .builder_method("KeepWire", move |_, wire| {
                handled.lock().unwrap().push(Event::Handler(wire.clone()));
            });
        if !matches!(codec, Codec::Off) {
            let parsed = Arc::clone(&events);
            let serialized = Arc::clone(&events);
            lighthouse = lighthouse.scalar_codec(
                "Tag",
                ScalarCodec::new(
                    move |wire| {
                        parsed.lock().unwrap().push(Event::Parse(wire.clone()));
                        Ok(match codec {
                            Codec::ArrayDomain => json!([wire.to_json(), N]),
                            Codec::Off | Codec::Identity => wire.to_json(),
                        })
                    },
                    move |domain| {
                        serialized.lock().unwrap().push(Event::Serialize(domain.clone()));
                        Ok(Value::from_json(domain.clone()))
                    },
                ),
            );
        }
        Self {
            graphql: GraphQL::build(lighthouse).unwrap(),
            codec,
            handler,
            events,
        }
    }

    async fn observe(&self, request: Request) -> Observation {
        self.events.lock().unwrap().clear();
        let response = self.graphql.execute_json(request, Context::new(Arc::new(NoData))).await;
        let events = std::mem::take(&mut *self.events.lock().unwrap());
        Observation { response, events }
    }

    fn request(&self, wire: &Json, variable: bool) -> Request {
        if variable {
            let ty = if self.handler { "WhereConditions" } else { "Envelope" };
            Request::new(format!("query($v: {ty}) {{ out: inspect(input: $v) sibling }}"))
                .variables(Variables::from_json(json!({"v": wire})))
        } else {
            let literal = Value::from_json(wire.clone());
            Request::new(format!("{{ out: inspect(input: {literal}) sibling }}"))
        }
    }
}

struct Case {
    name: &'static str,
    wire: Json,
    expected: Json,
    parsed: Vec<&'static str>,
}

fn builtin_cases() -> Vec<Case> {
    vec![
        Case {
            name: "builtin_singleton",
            wire: json!({"strings": V}),
            expected: json!({"strings": [V]}),
            parsed: vec![],
        },
        Case {
            name: "builtin_matrix_singleton",
            wire: json!({"rows": V}),
            expected: json!({"rows": [[V]]}),
            parsed: vec![],
        },
        Case {
            name: "builtin_flat",
            wire: json!({"rows": [V, N]}),
            expected: json!({"rows": [[V], [N]]}),
            parsed: vec![],
        },
        Case {
            name: "builtin_mixed",
            wire: json!({"rows": [V, [N, null]]}),
            expected: json!({"rows": [[V], [N, null]]}),
            parsed: vec![],
        },
        Case {
            name: "builtin_nested_input",
            wire: json!({"child": {"strings": V, "rows": [V, N]}}),
            expected: json!({"child": {"strings": [V], "rows": [[V], [N]]}}),
            parsed: vec![],
        },
    ]
}

fn custom_cases() -> Vec<Case> {
    vec![
        Case {
            name: "custom_singleton",
            wire: json!({"tags": V}),
            expected: json!({"tags": [V]}),
            parsed: vec![V],
        },
        Case {
            name: "custom_matrix_singleton",
            wire: json!({"matrix": V}),
            expected: json!({"matrix": [[V]]}),
            parsed: vec![V],
        },
        Case {
            name: "custom_flat",
            wire: json!({"matrix": [V, N]}),
            expected: json!({"matrix": [[V], [N]]}),
            parsed: vec![V, N],
        },
        Case {
            name: "custom_mixed",
            wire: json!({"matrix": [V, [N, null]]}),
            expected: json!({"matrix": [[V], [N, null]]}),
            parsed: vec![V, N],
        },
        Case {
            name: "custom_nested_input",
            wire: json!({"child": {"tags": V, "matrix": [V, N]}}),
            expected: json!({"child": {"tags": [V], "matrix": [[V], [N]]}}),
            parsed: vec![V, V, N],
        },
    ]
}

fn mixed_case() -> Case {
    Case {
        name: "mixed_builtin_and_codec",
        wire: json!({"strings": V, "rows": [V, [N, null]], "tags": V, "matrix": [V, N],
            "child": {"strings": N, "rows": V, "tags": N, "matrix": V}}),
        expected: json!({"strings": [V], "rows": [[V], [N, null]], "tags": [V], "matrix": [[V], [N]],
            "child": {"strings": [N], "rows": [[V]], "tags": [N], "matrix": [[V]]}}),
        parsed: vec![V, V, N, N, V],
    }
}

fn assert_success(observed: &Observation, expected_args: &Json, parsed: &[&str], label: &str) {
    let actual_args = observed.response["data"]["out"].clone();
    let expected_events = parsed
        .iter()
        .map(|wire| Event::Parse(Value::from(*wire)))
        .chain([Event::Resolve(actual_args)])
        .collect::<Vec<_>>();
    assert_eq!(observed.events, expected_events, "{label}: {observed:#?}");
    assert_eq!(
        observed.response,
        json!({"data": {"out": expected_args, "sibling": 1}}),
        "{label}: {observed:#?}"
    );
}

async fn assert_case(harness: &Harness, case: &Case, variable: bool) {
    let observed = harness.observe(harness.request(&case.wire, variable)).await;
    let parsed = if matches!(harness.codec, Codec::Off) {
        &[][..]
    } else {
        &case.parsed[..]
    };
    assert_success(
        &observed,
        &json!({"input": case.expected}),
        parsed,
        &format!("{} variable={variable}", case.name),
    );
}

async fn assert_off(name: &str, variable: bool) {
    let case = builtin_cases()
        .into_iter()
        .chain(custom_cases())
        .find(|case| case.name == name)
        .expect("frozen coercion fixture exists");
    let harness = Harness::new(Codec::Off, true, false);
    assert_case(&harness, &case, variable).await;
}

macro_rules! off_witness {
    ($selector:ident, $case:literal, $variable:literal) => {
        #[tokio::test]
        async fn $selector() {
            assert_off($case, $variable).await;
        }
    };
}

off_witness!(codec_off_builtin_singleton_literal, "builtin_singleton", false);
off_witness!(codec_off_builtin_singleton_variable, "builtin_singleton", true);
off_witness!(
    codec_off_builtin_matrix_singleton_literal,
    "builtin_matrix_singleton",
    false
);
off_witness!(
    codec_off_builtin_matrix_singleton_variable,
    "builtin_matrix_singleton",
    true
);
off_witness!(codec_off_builtin_flat_literal, "builtin_flat", false);
off_witness!(codec_off_builtin_flat_variable, "builtin_flat", true);
off_witness!(codec_off_builtin_mixed_literal, "builtin_mixed", false);
off_witness!(codec_off_builtin_mixed_variable, "builtin_mixed", true);
off_witness!(codec_off_builtin_nested_input_literal, "builtin_nested_input", false);
off_witness!(codec_off_builtin_nested_input_variable, "builtin_nested_input", true);
off_witness!(codec_off_custom_singleton_literal, "custom_singleton", false);
off_witness!(codec_off_custom_singleton_variable, "custom_singleton", true);
off_witness!(
    codec_off_custom_matrix_singleton_literal,
    "custom_matrix_singleton",
    false
);
off_witness!(
    codec_off_custom_matrix_singleton_variable,
    "custom_matrix_singleton",
    true
);
off_witness!(codec_off_custom_flat_literal, "custom_flat", false);
off_witness!(codec_off_custom_flat_variable, "custom_flat", true);
off_witness!(codec_off_custom_mixed_literal, "custom_mixed", false);
off_witness!(codec_off_custom_mixed_variable, "custom_mixed", true);
off_witness!(codec_off_custom_nested_input_literal, "custom_nested_input", false);
off_witness!(codec_off_custom_nested_input_variable, "custom_nested_input", true);

#[tokio::test]
async fn codec_on_mixed_builtin_lists_literal() {
    let harness = Harness::new(Codec::Identity, true, false);
    assert_case(&harness, &mixed_case(), false).await;
}

#[tokio::test]
async fn codec_on_mixed_builtin_lists_variable() {
    let harness = Harness::new(Codec::Identity, true, false);
    assert_case(&harness, &mixed_case(), true).await;
}

#[tokio::test]
async fn identity_codec_custom_lists_are_already_coerced() {
    let harness = Harness::new(Codec::Identity, true, false);
    for case in custom_cases() {
        for variable in [false, true] {
            assert_case(&harness, &case, variable).await;
        }
    }
}

#[tokio::test]
async fn ordinary_input_recursive_coercion_is_preserved() {
    for codec in [Codec::Off, Codec::Identity] {
        let harness = Harness::new(codec, false, false);
        for case in builtin_cases().into_iter().chain(custom_cases()).chain([mixed_case()]) {
            for variable in [false, true] {
                assert_case(&harness, &case, variable).await;
            }
        }
    }
}

#[tokio::test]
async fn explicit_lists_nulls_and_omission_are_preserved() {
    for global in [false, true] {
        for codec in [Codec::Off, Codec::Identity] {
            let harness = Harness::new(codec, global, false);
            for (wire, parsed) in [
                (Json::Null, vec![]),
                (json!({}), vec![]),
                (json!({"strings": [], "rows": [], "tags": [], "matrix": []}), vec![]),
                (
                    json!({"strings": null, "rows": [null, [], [null]], "tags": [null], "child": null}),
                    vec![],
                ),
                (
                    json!({"strings": [V, N], "rows": [[V], [], [N, null]], "tags": [V, null, N], "matrix": [[N]]}),
                    vec![V, N, N],
                ),
                (json!({"child": {"strings": [V], "tags": [N], "matrix": [[]]}}), vec![N]),
            ] {
                let case = Case {
                    name: "explicit_or_null",
                    expected: wire.clone(),
                    wire,
                    parsed,
                };
                for variable in [false, true] {
                    assert_case(&harness, &case, variable).await;
                }
            }
            let omitted = harness.observe(Request::new("{ out: inspect sibling }")).await;
            assert_success(&omitted, &json!({}), &[], "omitted argument");
            for variables in [json!({}), json!({"v": null})] {
                let observed = harness
                    .observe(
                        Request::new("query($v: Envelope) { out: inspect(input: $v) sibling }")
                            .variables(Variables::from_json(variables)),
                    )
                    .await;
                assert_success(
                    &observed,
                    &json!({"input": null}),
                    &[],
                    "missing or explicit-null variable",
                );
            }
        }
    }
}

#[tokio::test]
async fn global_id_decoding_modes_and_exact_keys_are_preserved() {
    for codec in [Codec::Off, Codec::Identity] {
        let harness = Harness::new(codec, true, false);
        for variable in [false, true] {
            let request = if variable {
                Request::new("query($v: ID, $exact: ID, $invalid: ID, $many: [ID], $matrix: [[ID]]) { out: decode(id: $v exact: $exact kind: $v pair: $v invalid: $invalid many: $many matrix: $matrix) sibling }")
                    .variables(Variables::from_json(json!({"v": V, "exact": EXACT, "invalid": INVALID,
                        "many": [V, EXACT, INVALID], "matrix": [[V], [EXACT, null]]})))
            } else {
                Request::new(format!(
                    r#"{{ out: decode(id: "{V}" exact: "{EXACT}" kind: "{V}" pair: "{V}" invalid: "{INVALID}" many: ["{V}", "{EXACT}", "{INVALID}"] matrix: [["{V}"], ["{EXACT}", null]]) sibling }}"#
                ))
            };
            let observed = harness.observe(request).await;
            assert_success(
                &observed,
                &json!({"id": 7, "exact": "007", "kind": "Tag", "pair": ["Tag", 7],
                "invalid": INVALID, "many": [7, "007", INVALID], "matrix": [[7], ["007", null]]}),
                &[],
                "ID decoding control",
            );
        }
    }
}

#[tokio::test]
async fn outer_global_id_does_not_enable_nested_decoding_or_sanitization() {
    let opaque = json!({"strings": V, "rows": [V, N], "id": V, "text": "  "});
    let wire = json!({"strings": [V], "tags": ["  raw  "], "id": V, "text": "  ",
        "child": {"id": EXACT, "text": "  keep  ", "tags": ["  child  "]}, "opaque": opaque});
    for global in [false, true] {
        for codec in [Codec::Off, Codec::Identity] {
            let harness = Harness::new(codec, global, false);
            let expected = if global {
                wire.clone()
            } else {
                json!({"strings": [V], "tags": ["raw"], "id": 7, "text": null,
                    "child": {"id": "007", "text": "keep", "tags": ["child"]}, "opaque": opaque})
            };
            let case = Case {
                name: "decode_sanitize_opaque_preservation",
                wire: wire.clone(),
                expected,
                parsed: vec!["  raw  ", "  child  "],
            };
            for variable in [false, true] {
                assert_case(&harness, &case, variable).await;
            }
        }
    }
}

#[tokio::test]
async fn custom_handler_wire_shapes_are_preserved() {
    for global in [false, true] {
        for codec in [Codec::Off, Codec::Identity] {
            let harness = Harness::new(codec, global, true);
            let mut case = mixed_case();
            case.name = "registered_handler_raw_shape";
            case.expected = case.wire.clone();
            for variable in [false, true] {
                assert_case(&harness, &case, variable).await;
            }
        }
    }
}

#[tokio::test]
async fn array_valued_scalar_domains_are_not_reinterpreted_as_input_lists() {
    for global in [false, true] {
        let harness = Harness::new(Codec::ArrayDomain, global, false);
        for wire in [json!({"tags": V, "matrix": V}), json!({"tags": [V], "matrix": [[V]]})] {
            let case = Case {
                name: "array_domain",
                wire,
                expected: json!({"tags": [[V, N]], "matrix": [[[V, N]]]}),
                parsed: vec![V, V],
            };
            for variable in [false, true] {
                assert_case(&harness, &case, variable).await;
            }
        }
    }
}
