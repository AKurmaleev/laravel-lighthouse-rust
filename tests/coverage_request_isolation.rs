//! Public HTTP/authentication/shared-cache composition for 0.18.1 (8777a70).
//! Rebound from the frozen characterization; current execution is required.
#![cfg(all(feature = "laravel", feature = "search"))]

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use laravel::container::Inject;
use laravel::http::{Request, Response};
use laravel::routing::Router;
use laravel::testing::{MakesHttpRequests, TestRequest};
use laravel_lighthouse::{InjectionValues, Lighthouse, LighthouseConfig, LighthouseServer, LighthouseServiceProvider};
use serde_json::{Value, json};
use tokio::sync::Barrier;
use tokio::task::JoinSet;

const DEADLINE: Duration = Duration::from_secs(10);
const QUERY: &str = r#"{
    user
    publicParent(ordinary: "same") { source child(scope: "caller-spoof") }
    privateParent(ordinary: "same") { source child(scope: "caller-spoof") }
    publicDropped(ordinary: "same", scope: "caller-spoof")
    privateDropped(ordinary: "same", scope: "caller-spoof")
}"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TrustedIngress {
    A,
    B,
    Missing,
}

impl TrustedIngress {
    fn index(self) -> usize {
        match self {
            Self::A => 0,
            Self::B => 1,
            Self::Missing => 2,
        }
    }

    fn marker(self) -> Value {
        match self {
            Self::A => json!("server-a"),
            Self::B => json!("server-b"),
            Self::Missing => Value::Null,
        }
    }

    fn path(self) -> &'static str {
        match self {
            Self::A => "/projection-cache-fixture/a",
            Self::B => "/projection-cache-fixture/b",
            Self::Missing => "/projection-cache-fixture/missing",
        }
    }
}

tokio::task_local! {
    // Independent expected-data oracle for resolvers whose injected argument is dropped or child-only.
    // This is not the injection source: the guard must attach InjectionValues for the child resolver.
    static EXPECTED_INGRESS: TrustedIngress;
}

struct Observed {
    guard_calls: [AtomicUsize; 3],
    root_calls: [[AtomicUsize; 4]; 3],
    child_calls: [AtomicUsize; 3],
    user_calls: [AtomicUsize; 3],
    cold_pairs: [Barrier; 4],
    rendezvous: [[AtomicUsize; 4]; 2],
}

impl Observed {
    fn new() -> Self {
        Self {
            guard_calls: std::array::from_fn(|_| AtomicUsize::new(0)),
            root_calls: std::array::from_fn(|_| std::array::from_fn(|_| AtomicUsize::new(0))),
            child_calls: std::array::from_fn(|_| AtomicUsize::new(0)),
            user_calls: std::array::from_fn(|_| AtomicUsize::new(0)),
            cold_pairs: std::array::from_fn(|_| Barrier::new(2)),
            rendezvous: std::array::from_fn(|_| std::array::from_fn(|_| AtomicUsize::new(0))),
        }
    }

    fn assert_counts(&self, requests: [usize; 3], populated: [usize; 3]) {
        for scope in 0..3 {
            assert_eq!(self.guard_calls[scope].load(Ordering::SeqCst), requests[scope]);
            assert_eq!(self.user_calls[scope].load(Ordering::SeqCst), requests[scope] * 2);
            assert_eq!(self.child_calls[scope].load(Ordering::SeqCst), requests[scope] * 4);
            for (field, calls) in self.root_calls[scope].iter().enumerate() {
                assert_eq!(
                    calls.load(Ordering::SeqCst),
                    populated[scope],
                    "scope {scope}, cached field {field}"
                );
            }
        }
    }
}

struct ProjectionGuard(Arc<Observed>);

impl laravel::auth::RequestGuard for ProjectionGuard {
    type User = common::User;

    async fn user(&self, request: &mut Request) -> laravel::Result<Option<Self::User>> {
        let ingress = *request.extension::<TrustedIngress>().expect("fixed fixture ingress");
        assert_eq!(EXPECTED_INGRESS.with(|value| *value), ingress);
        self.0.guard_calls[ingress.index()].fetch_add(1, Ordering::SeqCst);
        assert!(request.extension::<InjectionValues>().is_none());
        if ingress != TrustedIngress::Missing {
            request.extensions_mut().insert(
                InjectionValues::try_new(json!({"client": {"id": ingress.marker()}}).as_object().unwrap().clone())
                    .unwrap(),
            );
        }
        // All requests authenticate the same unmodified model; no DB connection crosses a rendezvous.
        Ok(Some(common::User::find(1).await?.expect("seeded user")))
    }
}

async fn fixed_ingress(
    server: Inject<LighthouseServer>,
    mut request: Request,
    ingress: TrustedIngress,
) -> laravel::Result<Response> {
    request.extensions_mut().insert(ingress);
    EXPECTED_INGRESS
        .scope(ingress, laravel_lighthouse::graphql(server, request))
        .await
}

async fn ingress_a(server: Inject<LighthouseServer>, request: Request) -> laravel::Result<Response> {
    fixed_ingress(server, request, TrustedIngress::A).await
}

async fn ingress_b(server: Inject<LighthouseServer>, request: Request) -> laravel::Result<Response> {
    fixed_ingress(server, request, TrustedIngress::B).await
}

async fn ingress_missing(server: Inject<LighthouseServer>, request: Request) -> laravel::Result<Response> {
    fixed_ingress(server, request, TrustedIngress::Missing).await
}

fn routes(route: &mut Router) {
    route.post(TrustedIngress::A.path(), ingress_a);
    route.post(TrustedIngress::B.path(), ingress_b);
    route.post(TrustedIngress::Missing.path(), ingress_missing);
}

fn lighthouse(observed: &Arc<Observed>) -> Lighthouse {
    let mut lighthouse = Lighthouse::new().schema_sdl(
        r#"
        type Query {
            user: ID! @field(resolver: "User")
            publicParent(ordinary: String): Parent @guard @field(resolver: "PublicParent") @cache
            privateParent(ordinary: String): Parent @guard @field(resolver: "PrivateParent") @cache(private: true)
            publicDropped(ordinary: String, scope: String @drop): String @guard
                @field(resolver: "PublicDropped") @cache @inject(context: "client.id", name: "scope")
            privateDropped(ordinary: String, scope: String @drop): String @guard
                @field(resolver: "PrivateDropped") @cache(private: true) @inject(context: "client.id", name: "scope")
        }
        type Parent {
            source: String
            child(scope: String): String @field(resolver: "Child") @inject(context: "client.id", name: "scope")
        }
        "#,
    );
    for (field, name) in ["PublicParent", "PrivateParent", "PublicDropped", "PrivateDropped"]
        .into_iter()
        .enumerate()
    {
        let observed = Arc::clone(observed);
        lighthouse = lighthouse.resolver(name, move |info| {
            let observed = Arc::clone(&observed);
            async move {
                let ingress = EXPECTED_INGRESS.with(|value| *value);
                let scope = ingress.index();
                assert_eq!(info.context.user().unwrap().attributes()["id"], 1);
                assert_eq!(info.args, json!({"ordinary": "same"}).as_object().unwrap().clone());
                let previous = observed.root_calls[scope][field].fetch_add(1, Ordering::SeqCst);
                if scope < 2 && previous == 0 {
                    observed.cold_pairs[field].wait().await;
                    observed.rendezvous[scope][field].fetch_add(1, Ordering::SeqCst);
                }
                if field < 2 {
                    Ok(json!({"source": ingress.marker()}))
                } else {
                    Ok(ingress.marker())
                }
            }
        });
    }
    let child = Arc::clone(observed);
    let user = Arc::clone(observed);
    lighthouse
        .resolver("Child", move |info| {
            let scope = EXPECTED_INGRESS.with(|value| value.index());
            child.child_calls[scope].fetch_add(1, Ordering::SeqCst);
            async move {
                assert_eq!(info.context.user().unwrap().attributes()["id"], 1);
                Ok(info.args["scope"].clone())
            }
        })
        .resolver("User", move |info| {
            let scope = EXPECTED_INGRESS.with(|value| value.index());
            user.user_calls[scope].fetch_add(1, Ordering::SeqCst);
            async move { Ok(info.context.user().unwrap().attributes()["id"].clone()) }
        })
}

fn batch(app: &laravel::Application, ingress: TrustedIngress) -> TestRequest {
    app.post(ingress.path())
        .header("x-client-id", "untrusted-header")
        .json(json!([
            {"query": QUERY, "extensions": {"client": {"id": "untrusted-json-a"}, "user": {"id": 999}}},
            {"query": QUERY, "extensions": {"client": {"id": "untrusted-json-b"}, "user": {"id": 998}}}
        ]))
}

fn expected(ingress: TrustedIngress) -> Value {
    let marker = ingress.marker();
    let operation = json!({"data": {
        "user": "1",
        "publicParent": {"source": marker, "child": marker},
        "privateParent": {"source": marker, "child": marker},
        "publicDropped": marker,
        "privateDropped": marker
    }});
    json!([operation, operation])
}

async fn assert_pair(app: &laravel::Application, ingresses: [TrustedIngress; 2]) {
    let mut tasks = JoinSet::new();
    for ingress in ingresses {
        let request = batch(app, ingress);
        let _abort = tasks.spawn(async move {
            let response = request.await;
            response.assert_ok();
            (ingress, response.json())
        });
    }
    let mut outcomes = Vec::new();
    let completed = tokio::time::timeout(DEADLINE, async {
        while let Some(outcome) = tasks.join_next().await {
            outcomes.push(outcome);
        }
    })
    .await;
    if completed.is_err() {
        tasks.abort_all();
        tokio::time::timeout(DEADLINE, async {
            while let Some(outcome) = tasks.join_next().await {
                outcomes.push(outcome);
            }
        })
        .await
        .expect("aborted HTTP tasks must terminate before relinquishing test custody");
    }
    assert!(tasks.is_empty(), "no task may be detached");
    assert!(
        completed.is_ok(),
        "HTTP peers must rendezvous and complete; outcomes: {outcomes:?}"
    );
    assert_eq!(outcomes.len(), 2);
    let mut seen = [false; 3];
    for outcome in outcomes {
        let (ingress, body) = outcome.expect("HTTP task must not panic or be cancelled");
        assert!(ingresses.contains(&ingress));
        assert!(!std::mem::replace(&mut seen[ingress.index()], true));
        assert_eq!(body, expected(ingress), "{ingress:?}");
    }
}

#[laravel::test]
async fn overlapping_guarded_http_projections_partition_shared_field_cache() {
    let observed = Arc::new(Observed::new());
    let guard = Arc::clone(&observed);
    let provider = LighthouseServiceProvider::new(lighthouse(&observed)).auth_via::<ProjectionGuard>();
    let app = common::app_from(
        common::configure_with(provider)
            .with_envs([
                ("APP_ENV", "testing"),
                ("APP_DEBUG", "false"),
                ("LIGHTHOUSE_DEBUG", "false"),
                ("CACHE_STORE", "memory"),
                ("SESSION_DRIVER", "memory"),
                ("QUEUE_CONNECTION", "sync"),
                ("BROADCAST_CONNECTION", "discard"),
                ("WORKFLOW_STORE", "memory"),
                ("FEATURE_STORE", "memory"),
                ("OTEL_SDK_DISABLED", "true"),
            ])
            .with_config(|config, _| {
                let config = config.section_mut::<LighthouseConfig>();
                config.route_group = "none".into();
                config.debug = Some(false);
                config.validate_on_boot = false;
                config.max_query_complexity = 0;
                config.max_query_depth = 0;
            })
            .with_routing(|routing, _| {
                routing.routes(routes);
            })
            .with_services(move |services| {
                services.instance(ProjectionGuard(guard));
            }),
    )
    .await;

    assert_pair(&app, [TrustedIngress::A, TrustedIngress::B]).await;
    observed.assert_counts([1, 1, 0], [1, 1, 0]);
    for scope in &observed.rendezvous {
        for rendezvous in scope {
            assert_eq!(rendezvous.load(Ordering::SeqCst), 1);
        }
    }

    assert_pair(&app, [TrustedIngress::B, TrustedIngress::A]).await;
    observed.assert_counts([2, 2, 0], [1, 1, 0]);

    for requests in 1..=2 {
        let response = tokio::time::timeout(DEADLINE, async { batch(&app, TrustedIngress::Missing).await })
            .await
            .expect("missing-projection control must complete");
        response.assert_ok();
        assert_eq!(response.json(), expected(TrustedIngress::Missing));
        observed.assert_counts([2, 2, requests], [1, 1, 1]);
    }

    assert_pair(&app, [TrustedIngress::A, TrustedIngress::B]).await;
    observed.assert_counts([3, 3, 2], [1, 1, 1]);
}
