//! The schema every case runs against, with resolvers that return fixed data and record when they run.

use std::future::poll_fn;
use std::sync::{Arc, Mutex};
use std::task::Poll;

use futures_util::future::BoxFuture;
use laravel_lighthouse::query::{Aggregate, QuerySpec};
use laravel_lighthouse::schema::Value as SchemaValue;
use laravel_lighthouse::{
    DataSource, Error, GraphQL, Lighthouse, Mutation, MutationOutput, ResolveInfo, Result, Row, ScalarCodec,
};
use serde_json::{Map, Value, json};

/// Fields without `@field` read the attribute of the same name from their parent's data.
const SDL: &str = r#"
type Query {
    # Leaves
    one: Int @field(resolver: "Fixed")
    two: Int @field(resolver: "Fixed")
    slow: Int @field(resolver: "Slow")
    nothing: Int @field(resolver: "Fixed")
    fail: Int @field(resolver: "Fail")
    failStrict: Int! @field(resolver: "Fail")
    failInternal: Int @field(resolver: "FailInternal")

    # Arguments: each returns the arguments its resolver received
    args(
        int: Int
        float: Float
        string: String
        boolean: Boolean
        id: ID
        color: Color
        even: Even
        ints: [Int]
        strictInts: [Int!]
        matrix: [[Int]]
        point: Point
        line: Line
        node: Node
        points: [Point]
    ): JSON @field(resolver: "Args")
    echoId(id: ID): ID @field(resolver: "EchoId")
    required(n: Int!): JSON @field(resolver: "Args")
    defaulted(n: Int = 7): JSON @field(resolver: "Args")
    strictDefaulted(n: Int! = 7): JSON @field(resolver: "Args")

    # Objects and lists of them. The second item of a list of boxes fails its `flaky` field.
    box: Box @field(resolver: "Fixed")
    strictBox: Box! @field(resolver: "Fixed")
    boxes: [Box] @field(resolver: "Boxes")
    boxesOfStrict: [Box!] @field(resolver: "Boxes")
    strictBoxes: [Box]! @field(resolver: "Boxes")
    strictBoxesOfStrict: [Box!]! @field(resolver: "Boxes")
    boxesWithNull: [Box] @field(resolver: "Fixed")
    boxGrid: [[Box]] @field(resolver: "Fixed")

    # Lists of leaves
    ints: [Int] @field(resolver: "Fixed")
    intsOfStrict: [Int!] @field(resolver: "Fixed")
    matrix: [[Int]] @field(resolver: "Fixed")
    matrixWithNull: [[Int]] @field(resolver: "Fixed")
    matrixOfStrict: [[Int!]] @field(resolver: "Fixed")
    empty: [Int!]! @field(resolver: "Fixed")
    noList: [Int] @field(resolver: "Fixed")

    # Abstract types
    animal: Animal @field(resolver: "Fixed")
    animals: [Animal!]! @field(resolver: "Fixed")
    pet: Pet @field(resolver: "Fixed")
    pets: [Pet] @field(resolver: "Fixed")
    petsWithNull: [Pet] @field(resolver: "Fixed")
    unknownAnimal: Animal @field(resolver: "Fixed")
    unnamedAnimal: Animal @field(resolver: "Fixed")
    unknownPet: Pet @field(resolver: "Fixed")

    # Result coercion
    wholeNumber: Int @field(resolver: "Fixed")
    fraction: Int @field(resolver: "Fixed")
    word: Int @field(resolver: "Fixed")
    numericText: Int @field(resolver: "Fixed")
    numericTextTooLarge: Int @field(resolver: "Fixed")
    decimalText: Int @field(resolver: "Fixed")
    negativeDecimalText: Int @field(resolver: "Fixed")
    largestDecimalText: Int @field(resolver: "Fixed")
    decimalTexts: [Int!] @field(resolver: "Fixed")
    fractionText: Int @field(resolver: "Fixed")
    decimalTextTooLarge: Int @field(resolver: "Fixed")
    decimalTextTooSmall: Int @field(resolver: "Fixed")
    infiniteText: Int @field(resolver: "Fixed")
    emptyText: Int @field(resolver: "Fixed")
    boolTrueAsInt: Int @field(resolver: "Fixed")
    boolFalseAsInt: Int @field(resolver: "Fixed")
    largest: Int @field(resolver: "Fixed")
    smallest: Int @field(resolver: "Fixed")
    tooLarge: Int @field(resolver: "Fixed")
    unsignedTooLarge: Int @field(resolver: "Fixed")
    tooSmall: Int @field(resolver: "Fixed")
    requiredFraction: Int! @field(resolver: "Fixed")
    badInts: [Int] @field(resolver: "Fixed")
    badStrictInts: [Int!] @field(resolver: "Fixed")
    badIntRows: [[Int!]] @field(resolver: "Fixed")
    badRequiredIntRows: [[Int!]!] @field(resolver: "Fixed")
    intAsFloat: Float @field(resolver: "Fixed")
    notANumber: Float @field(resolver: "Fixed")
    objectAsString: String @field(resolver: "Fixed")
    numberAsId: ID @field(resolver: "Fixed")
    textAsId: ID @field(resolver: "Fixed")
    color: Color @field(resolver: "Fixed")
    unknownColor: Color @field(resolver: "Fixed")
    colors: [Color] @field(resolver: "Fixed")
    shout: Shout @field(resolver: "Fixed")
    strictShouts: [Shout!] @field(resolver: "Fixed")
    brokenShout: Shout @field(resolver: "Fixed")
    leafAsList: [Int] @field(resolver: "Fixed")
    listAsLeaf: Int @field(resolver: "Fixed")
    leafAsObject: Box @field(resolver: "Fixed")

    old: Int @field(resolver: "Fixed") @deprecated(reason: "Use one.")
}

type Mutation {
    save(x: Int): Int @field(resolver: "Count")
    slowSave: Int @field(resolver: "SlowCount")
    strictIntsWithNull: [Int!]! @field(resolver: "Fixed")
    touch: Box @field(resolver: "Fixed")
    fail: Int @field(resolver: "Fail")
    failStrict: Int! @field(resolver: "Fail")
}

type Box {
    id: ID!
    a: Int
    b: Int
    slow: Int @field(resolver: "Slow")
    "Null, although the type does not allow it."
    missing: Int!
    fail: Int @field(resolver: "Fail")
    failStrict: Int! @field(resolver: "Fail")
    flaky: Int! @field(resolver: "Flaky")
    box: Box @field(resolver: "Fixed")
    strictBox: Box! @field(resolver: "Fixed")
    strictBoxesOfStrict: [Box!]! @field(resolver: "Boxes")
}

interface Animal { id: ID! name: String }
type Dog implements Animal { id: ID! name: String barks: Boolean }
type Cat implements Animal { id: ID! name: String lives: Int nick: String }
union Pet = Dog | Cat

"The colors."
enum Color { RED GREEN BLUE @deprecated(reason: "Out of paint.") }

input Point { x: Int! y: Int = 5 color: Color tags: [String!] inner: Point }
input Line { start: Point = {x: 1, y: 7, inner: {x: 2}} }
input Node { x: Int = 1 next: Node = null }

"Any JSON value."
scalar JSON
"An even integer."
scalar Even
"Lower case for resolvers, upper case for clients."
scalar Shout
"#;

/// The result of each `Fixed` field.
fn fixed(info: &ResolveInfo) -> Value {
    match info.field_name() {
        "one" | "old" => json!(1),
        "two" => json!(2),
        "nothing" | "noList" => Value::Null,
        "box" | "strictBox" | "touch" => json!({ "id": 1, "a": 1, "b": 2 }),
        "boxesWithNull" => json!([{ "id": 1, "a": 1, "b": 2 }, null]),
        "boxGrid" => json!([[{ "id": 1, "a": 1, "b": 2 }], [], [{ "id": 3, "a": 3, "b": 4 }]]),
        "ints" => json!(["1", null, 3]),
        "intsOfStrict" | "strictIntsWithNull" => json!([1, null, 3]),
        "matrix" | "matrixOfStrict" => json!([[1, 2], [], [3, null]]),
        "matrixWithNull" => json!([[1], null]),
        "empty" => json!([]),
        "animal" => json!({ "__typename": "Dog", "id": 1, "name": "Rex", "barks": true }),
        "pet" => json!({ "__typename": "Cat", "id": 2, "name": "Tom", "lives": 9, "nick": "Tommy" }),
        "animals" | "pets" => json!([
            { "__typename": "Dog", "id": 1, "name": "Rex", "barks": true },
            { "__typename": "Cat", "id": 2, "name": "Tom", "lives": 9, "nick": "Tommy" },
        ]),
        "petsWithNull" => json!([{ "__typename": "Dog", "id": 1, "name": "Rex", "barks": true }, null]),
        "unknownAnimal" | "unknownPet" => json!({ "__typename": "Box", "id": 1 }),
        "unnamedAnimal" => json!({ "id": 1, "name": "Rex" }),
        "wholeNumber" => json!(2.0),
        "fraction" => json!(1.5),
        "word" => json!("one"),
        "numericText" => json!(" 42 "),
        "numericTextTooLarge" => json!("2147483648"),
        "decimalText" => json!("12.00"),
        "negativeDecimalText" => json!("-3.0"),
        "largestDecimalText" => json!("2147483647.00"),
        "decimalTexts" => json!(["12.00", "4.0"]),
        "fractionText" => json!("12.50"),
        "decimalTextTooLarge" => json!("2147483648.00"),
        "decimalTextTooSmall" => json!("-2147483649.00"),
        "infiniteText" => json!("inf"),
        "emptyText" => json!(""),
        "boolTrueAsInt" => json!(true),
        "boolFalseAsInt" => json!(false),
        "largest" => json!(i32::MAX),
        "smallest" => json!(i32::MIN),
        "tooLarge" => json!(i64::from(i32::MAX) + 1),
        "unsignedTooLarge" => json!(u64::MAX),
        "tooSmall" => json!(i64::from(i32::MIN) - 1),
        "requiredFraction" => json!(1.5),
        "badInts" | "badStrictInts" => json!([1, 1.5, 2.5, 4]),
        "badIntRows" | "badRequiredIntRows" => {
            json!([[1, 1.5, 2.5, 4], [5, 6, 7.5], [9, 10]])
        }
        "intAsFloat" => json!(3),
        // JSON has no literal for it, so a resolver can only hand it over as text.
        "notANumber" => json!("NaN"),
        "objectAsString" => json!({ "text": "one" }),
        "numberAsId" => json!(7),
        "textAsId" => json!("a-1"),
        "color" => json!("GREEN"),
        "unknownColor" => json!("PINK"),
        "colors" => json!(["RED", "PINK", "BLUE"]),
        "shout" => json!("hi"),
        "strictShouts" => json!(["ok", 5, null]),
        "brokenShout" | "leafAsList" | "leafAsObject" => json!(5),
        "listAsLeaf" => json!([1]),
        other => panic!("no fixed result for {}.{other}", info.parent_type()),
    }
}

/// Names of resolvers in the order they started and finished, as `start save` and `end save`.
#[derive(Clone, Default)]
pub struct Events(Arc<Mutex<Vec<String>>>);

impl Events {
    fn push(&self, event: String) -> usize {
        let mut events = self.0.lock().unwrap();
        events.push(event);
        events.iter().filter(|event| event.starts_with("start")).count()
    }

    pub fn all(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    /// The fields whose resolver ran, in the order they started.
    pub fn started(&self) -> Vec<String> {
        self.all()
            .iter()
            .filter_map(|event| event.strip_prefix("start ").map(str::to_owned))
            .collect()
    }
}

/// Give the other futures of the request a few turns.
async fn yield_now() {
    for _ in 0..3 {
        let mut yielded = false;
        poll_fn(|cx| {
            if std::mem::replace(&mut yielded, true) {
                return Poll::Ready(());
            }
            cx.waker().wake_by_ref();
            Poll::Pending
        })
        .await;
    }
}

/// Sort the keys at every level. Arguments and input objects are unordered maps, so cases must not depend on the
/// order in which an engine hands them over.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(fields) => {
            let mut fields: Vec<_> = fields.into_iter().map(|(name, value)| (name, sorted(value))).collect();
            fields.sort_by(|(a, _), (b, _)| a.cmp(b));
            Value::Object(Map::from_iter(fields))
        }
        Value::Array(items) => items.into_iter().map(sorted).collect(),
        other => other,
    }
}

pub fn graphql(events: &Events) -> GraphQL {
    // `result` gets the number of the call within the request, counted from one.
    let resolver = |slow: bool, result: fn(&ResolveInfo, usize) -> Result<Value>| {
        let events = events.clone();
        move |info: ResolveInfo| {
            let events = events.clone();
            async move {
                let call = events.push(format!("start {}", info.field_name()));
                if slow {
                    yield_now().await;
                }
                events.push(format!("end {}", info.field_name()));
                result(&info, call)
            }
        }
    };
    let shout = ScalarCodec::new(
        |value| match value {
            SchemaValue::String(text) => Ok(json!(text.to_lowercase())),
            _ => Err(Error::client("Expected text.")),
        },
        |value| match value {
            Value::String(text) => Ok(SchemaValue::String(text.to_uppercase())),
            _ => Err(Error::client("Expected text.")),
        },
    );

    let mut lighthouse = Lighthouse::new()
        .schema_sdl(SDL)
        .scalar("Even", |value| value.as_i64().is_some_and(|number| number % 2 == 0))
        .scalar_codec("Shout", shout)
        .resolver("Fixed", resolver(false, |info, _| Ok(fixed(info))))
        .resolver("Slow", resolver(true, |_, _| Ok(json!(10))))
        .resolver("Count", resolver(false, |_, call| Ok(json!(call))))
        .resolver("SlowCount", resolver(true, |_, call| Ok(json!(call))))
        .resolver(
            "Args",
            resolver(false, |info, _| Ok(sorted(Value::Object(info.args.clone())))),
        )
        .resolver("EchoId", resolver(false, |info, _| Ok(info.args["id"].clone())))
        .resolver(
            "Boxes",
            resolver(false, |_, _| {
                Ok(json!([{ "id": 1, "a": 1, "b": 2 }, { "id": 2, "a": 3, "b": 4 }]))
            }),
        )
        .resolver("Fail", resolver(false, |_, _| Err(Error::client("It failed."))))
        .resolver(
            "FailInternal",
            resolver(false, |_, _| Err(Error::internal("A private detail."))),
        )
        .resolver(
            "Flaky",
            resolver(false, |info, _| match info.root.as_ref().map(|root| &root["id"]) {
                Some(id) if id == 2 => Err(Error::client("It failed.")),
                id => Ok(json!(id)),
            }),
        );
    // Lighthouse cleans string arguments by default. The cases are about what the engine passes on.
    let settings = lighthouse.settings_mut();
    settings.trim_strings = false;
    settings.convert_empty_strings_to_null = false;

    GraphQL::build(lighthouse).unwrap()
}

/// No field of the schema reads or writes models.
pub struct NoData;

impl DataSource for NoData {
    fn select(&self, _: QuerySpec) -> BoxFuture<'_, Result<Vec<Row>>> {
        panic!("the conformance schema has no models")
    }

    fn aggregate(
        &self,
        _: QuerySpec,
        _: Aggregate,
        _: String,
        _: Option<String>,
    ) -> BoxFuture<'_, Result<Vec<(Value, Value)>>> {
        panic!("the conformance schema has no models")
    }

    fn mutate(&self, _: Vec<Mutation>) -> BoxFuture<'_, Result<Vec<MutationOutput>>> {
        panic!("the conformance schema has no models")
    }
}
