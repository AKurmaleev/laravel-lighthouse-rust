<?php declare(strict_types=1);

namespace Compatibility;

final class VariableCases
{
    /**
     * Variable defaults with @skip, @include, filters and writes.
     *
     * @return array<string, array{request: array{query: string, variables: array, user?: int}, expected: array, rust?: array}>
     */
    public static function all(): array
    {
        return [
            'A missing required operation variable prevents earlier mutation fields from writing' => [
                'request' => [
                    'query' => 'mutation ($name: String!) { first: createTopic(name: "New") { id } second: createTopic(name: $name) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Variable "$name" of required type "String!" was not provided.', 'path' => null]],
                ],
            ],
            'An explicit null for a non-null variable prevents earlier mutation fields from writing' => [
                'request' => [
                    'query' => 'mutation ($summary: String!) { createTopic(name: "New") { id } renameArticle(id: 100, summary: $summary) { id } }',
                    'variables' => ['summary' => null],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Variable "$summary" of non-null type "String!" must not be null.', 'path' => null]],
                ],
            ],
            '@skip takes a true variable default' => [
                'request' => [
                    'query' => 'query ($s: Boolean = true) { articles { id title @skip(if: $s) } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['articles' => [['id' => '100'], ['id' => '101'], ['id' => '102'], ['id' => '103']]],
                ],
            ],
            'A supplied variable overrides the @skip default' => [
                'request' => [
                    'query' => 'query ($s: Boolean = true) { articles { id title @skip(if: $s) } }',
                    'variables' => ['s' => false],
                ],
                'expected' => [
                    'data' => [
                        'articles' => [
                            ['id' => '100', 'title' => 'Engines'],
                            ['id' => '101', 'title' => 'Notes'],
                            ['id' => '102', 'title' => 'Compilers'],
                            ['id' => '103', 'title' => 'Orphan'],
                        ],
                    ],
                ],
            ],
            '@include takes a false variable default' => [
                'request' => [
                    'query' => 'query ($i: Boolean = false) { articles { id writer @include(if: $i) { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['articles' => [['id' => '100'], ['id' => '101'], ['id' => '102'], ['id' => '103']]],
                ],
            ],
            'A supplied variable overrides the @include default' => [
                'request' => [
                    'query' => 'query ($i: Boolean = false) { articles { id writer @include(if: $i) { id } } }',
                    'variables' => ['i' => true],
                ],
                'expected' => [
                    'data' => [
                        'articles' => [
                            ['id' => '100', 'writer' => ['id' => '1']],
                            ['id' => '101', 'writer' => ['id' => '1']],
                            ['id' => '102', 'writer' => ['id' => '2']],
                            ['id' => '103', 'writer' => null],
                        ],
                    ],
                ],
            ],
            '@skip wins over @include' => [
                'request' => [
                    'query' => '{ articles { id title @include(if: true) @skip(if: true) } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['articles' => [['id' => '100'], ['id' => '101'], ['id' => '102'], ['id' => '103']]],
                ],
            ],
            '@skip on a fragment spread' => [
                'request' => [
                    'query' => 'query ($s: Boolean = false) { articles { id ...T @skip(if: $s) } } fragment T on Article { title }',
                    'variables' => ['s' => true],
                ],
                'expected' => [
                    'data' => ['articles' => [['id' => '100'], ['id' => '101'], ['id' => '102'], ['id' => '103']]],
                ],
            ],
            'A skipped selection does not merge into a repeated field' => [
                'request' => [
                    'query' => '{ articles { id writer @skip(if: true) { name } writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'articles' => [
                            ['id' => '100', 'writer' => ['id' => '1']],
                            ['id' => '101', 'writer' => ['id' => '1']],
                            ['id' => '102', 'writer' => ['id' => '2']],
                            ['id' => '103', 'writer' => null],
                        ],
                    ],
                ],
            ],
            'Skipping the only query field (PHP returns an empty list as data, Rust an empty object)' => [
                'request' => [
                    'query' => '{ articles @skip(if: true) { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => []],
                'rust' => ['data' => (object) []],
            ],
            'A skipped mutation field writes nothing (PHP returns an empty list as data, Rust an empty object)' => [
                'request' => [
                    'query' => 'mutation ($s: Boolean = true) { createTopic(name: "skipped") @skip(if: $s) { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => []],
                'rust' => ['data' => (object) []],
            ],
            'An included mutation field writes' => [
                'request' => [
                    'query' => 'mutation ($i: Boolean = false) { createTopic(name: "inc") @include(if: $i) { id } }',
                    'variables' => ['i' => true],
                ],
                'expected' => ['data' => ['createTopic' => ['id' => '4']], 'add' => ['topics' => [[4, 'inc']]]],
            ],
            'An operation default filters through @eq' => [
                'request' => [
                    'query' => 'query ($label: String = "blue") { notes(label: $label) { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['notes' => [['id' => '22']]]],
            ],
            'Explicit null overrides an operation default on @eq' => [
                'request' => [
                    'query' => 'query ($label: String = "blue") { notes(label: $label) { id } }',
                    'variables' => ['label' => null],
                ],
                'expected' => ['data' => ['notes' => [['id' => '11']]]],
            ],
            'An operation list default filters through @in' => [
                'request' => [
                    'query' => 'query ($l: [String!] = ["green"]) { notes(labels: $l) { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['notes' => [['id' => '44']]]],
            ],
            'A single value as list default filters through @in' => [
                'request' => [
                    'query' => 'query ($l: [String!] = "green") { notes(labels: $l) { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['notes' => [['id' => '44']]]],
            ],
            'An operation input object default filters through @whereBetween' => [
                'request' => [
                    'query' => 'query ($r: NoteIdRange = {from: 20, to: 40}) { notes(idRange: $r) { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['notes' => [['id' => '22']]]],
            ],
            'An omitted variable inside an input object uses its default' => [
                'request' => [
                    'query' => 'query ($from: Int = 20) { notes(idRange: {from: $from, to: 40}) { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['notes' => [['id' => '22']]]],
            ],
            'An omitted variable inside a list uses its default' => [
                'request' => [
                    'query' => 'query ($l: String = "blue") { notes(labels: ["green", $l]) { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['notes' => [['id' => '22'], ['id' => '44']]]],
            ],
            'An operation default is written' => [
                'request' => [
                    'query' => 'mutation ($t: String = "defaulted") { createTopic(name: $t) { name } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createTopic' => ['name' => 'defaulted']],
                    'add' => ['topics' => [[4, 'defaulted']]],
                ],
            ],
            'An operation default inside an input object is written' => [
                'request' => [
                    'query' => 'mutation ($s: String = "sum") { createArticle(input: {title: "T", summary: $s}) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticle' => ['summary' => 'sum']],
                    'add' => ['articles' => [[104, null, 'T', 'sum', 'draft']]],
                ],
            ],
            'Explicit null overrides an operation default in a write' => [
                'request' => [
                    'query' => 'mutation ($s: String = "d") { updateArticle(input: {id: 100, summary: $s}) { summary } }',
                    'variables' => ['s' => null],
                ],
                'expected' => [
                    'data' => ['updateArticle' => ['summary' => null]],
                    'add' => ['articles' => [[100, 1, 'Engines', null, 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'An omitted variable in an input field leaves the column unchanged' => [
                'request' => [
                    'query' => 'mutation ($s: String) { updateArticle(input: {id: 100, summary: $s}) { summary } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['updateArticle' => ['summary' => 'Gears']]],
            ],
            'An omitted field of an input object variable leaves the column unchanged' => [
                'request' => [
                    'query' => 'mutation ($i: UpdateArticleInput!) { updateArticle(input: $i) { title summary } }',
                    'variables' => ['i' => ['id' => '100', 'title' => 'T']],
                ],
                'expected' => [
                    'data' => ['updateArticle' => ['title' => 'T', 'summary' => 'Gears']],
                    'add' => ['articles' => [[100, 1, 'T', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'An omitted variable for a required column in an update leaves it unchanged' => [
                'request' => [
                    'query' => 'mutation ($t: String) { updateArticle(input: {id: 100, title: $t, summary: "n"}) { title summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateArticle' => ['title' => 'Engines', 'summary' => 'n']],
                    'add' => ['articles' => [[100, 1, 'Engines', 'n', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'An omitted variable for a nullable argument leaves the column unchanged' => [
                'request' => [
                    'query' => 'mutation ($s: String) { renameArticle(id: 100, title: "T", summary: $s) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['renameArticle' => ['summary' => 'Gears']],
                    'add' => ['articles' => [[100, 1, 'T', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'An omitted variable in an input field keeps the database default on create' => [
                'request' => [
                    'query' => 'mutation ($s: String) { createArticle(input: {title: "T", status: $s}) { status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticle' => ['status' => 'draft']],
                    'add' => ['articles' => [[104, null, 'T', null, 'draft']]],
                ],
            ],
            'An omitted variable for an argument keeps the database default on create' => [
                'request' => [
                    'query' => 'mutation ($s: String) { draftArticle(title: "T", status: $s) { status summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['draftArticle' => ['status' => 'draft', 'summary' => 'Sketch']],
                    'add' => ['articles' => [[104, null, 'T', 'Sketch', 'draft']]],
                ],
            ],
            'An omitted variable takes the argument default in the schema' => [
                'request' => [
                    'query' => 'mutation ($s: String) { draftArticle(title: "T", summary: $s) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['draftArticle' => ['summary' => 'Sketch']],
                    'add' => ['articles' => [[104, null, 'T', 'Sketch', 'draft']]],
                ],
            ],
            'An omitted variable in a @createMany item keeps the database default' => [
                'request' => [
                    'query' => 'mutation ($s: String) { createArticles(inputs: [{title: "T", status: $s}, {title: "U", status: "published"}]) { status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticles' => [['status' => 'draft'], ['status' => 'published']]],
                    'add' => ['articles' => [[104, null, 'T', null, 'draft'], [105, null, 'U', null, 'published']]],
                ],
            ],
            'An omitted variable in an @updateMany item leaves the column unchanged' => [
                'request' => [
                    'query' => 'mutation ($s: String) { updateArticles(inputs: [{id: 100, title: "T", summary: $s}]) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateArticles' => [['summary' => 'Gears']]],
                    'add' => ['articles' => [[100, 1, 'T', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'An omitted variable in an @upsert leaves the column unchanged' => [
                'request' => [
                    'query' => 'mutation ($s: String) { upsertArticle(input: {id: 100, title: "T", summary: $s}) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['upsertArticle' => ['summary' => 'Gears']],
                    'add' => ['articles' => [[100, 1, 'T', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'An omitted variable in a nested update leaves the column unchanged' => [
                'request' => [
                    'query' => 'mutation ($s: String) { updateWriter(input: {id: 1, articles: {update: [{id: 100, title: "T", summary: $s}]}}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateWriter' => ['id' => '1']],
                    'add' => ['articles' => [[100, 1, 'T', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'An omitted variable for a nested operation runs nothing' => [
                'request' => [
                    'query' => 'mutation ($t: UpdateTopicsRelation) { updateArticle(input: {id: 100, title: "T", topics: $t}) { title } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateArticle' => ['title' => 'T']],
                    'add' => ['articles' => [[100, 1, 'T', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'An omitted variable takes the default of an input field' => [
                'request' => [
                    'query' => 'mutation ($s: String) { describeArticle(input: {title: "T", summary: $s}) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['describeArticle' => ['summary' => 'Plain']],
                    'add' => ['articles' => [[104, null, 'T', 'Plain', 'draft']]],
                ],
            ],
            'An omitted input variable takes the argument default' => [
                'request' => [
                    'query' => 'mutation ($i: DescribedArticleInput) { describeArticle(input: $i) { title summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['describeArticle' => ['title' => 'Fallback', 'summary' => 'Given']],
                    'add' => ['articles' => [[104, null, 'Fallback', 'Given', 'draft']]],
                ],
            ],
            'An input field left out of a create takes its schema default' => [
                'request' => [
                    'query' => 'mutation { describeArticle(input: {title: "T"}) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['describeArticle' => ['summary' => 'Plain']],
                    'add' => ['articles' => [[104, null, 'T', 'Plain', 'draft']]],
                ],
            ],
            'An input field left out of an @update (PHP writes its default, Rust leaves the column unchanged)' => [
                'request' => [
                    'query' => 'mutation { redescribeArticle(input: {id: 100, title: "T"}) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['redescribeArticle' => ['summary' => 'Plain']],
                    'add' => ['articles' => [[100, 1, 'T', 'Plain', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
                'rust' => [
                    'data' => ['redescribeArticle' => ['summary' => 'Gears']],
                    'add' => ['articles' => [[100, 1, 'T', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'An input field left out of an @updateMany item (PHP writes its default, Rust leaves the column unchanged)' => [
                'request' => [
                    'query' => 'mutation { redescribeArticles(inputs: [{id: 100, title: "T"}]) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['redescribeArticles' => [['summary' => 'Plain']]],
                    'add' => ['articles' => [[100, 1, 'T', 'Plain', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
                'rust' => [
                    'data' => ['redescribeArticles' => [['summary' => 'Gears']]],
                    'add' => ['articles' => [[100, 1, 'T', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'An input field left out of an @upsert of an existing row (PHP writes its default, Rust leaves the column unchanged)' => [
                'request' => [
                    'query' => 'mutation { redescribeOrCreateArticle(input: {id: 100, title: "T"}) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['redescribeOrCreateArticle' => ['summary' => 'Plain']],
                    'add' => ['articles' => [[100, 1, 'T', 'Plain', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
                'rust' => [
                    'data' => ['redescribeOrCreateArticle' => ['summary' => 'Gears']],
                    'add' => ['articles' => [[100, 1, 'T', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'Input fields left out of nested writes (PHP writes their defaults, Rust leaves them absent)' => [
                'request' => [
                    'query' => 'mutation { describeWriterArticles(input: {id: 1, articles: {create: [{title: "N"}], update: [{id: 100, title: "T"}]}}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['describeWriterArticles' => ['id' => '1']],
                    'add' => ['articles' => [[100, 1, 'T', 'Plain', 'published'], [104, 1, 'N', 'Plain', 'draft']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
                'rust' => [
                    'data' => ['describeWriterArticles' => ['id' => '1']],
                    'add' => ['articles' => [[100, 1, 'T', 'Gears', 'published'], [104, 1, 'N', null, 'draft']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'A full input variable applies defaults but preserves null and supplied values' => [
                'request' => [
                    'query' => <<<'GRAPHQL'
                        mutation ($defaulted: DescribedArticleInput!, $explicitNull: DescribedArticleInput!, $provided: DescribedArticleInput!) {
                            defaulted: describeArticle(input: $defaulted) { summary }
                            explicitNull: describeArticle(input: $explicitNull) { summary }
                            provided: describeArticle(input: $provided) { summary }
                        }
                        GRAPHQL,
                    'variables' => [
                        'defaulted' => ['title' => 'T'],
                        'explicitNull' => ['title' => 'U', 'summary' => null],
                        'provided' => ['title' => 'V', 'summary' => 'Supplied'],
                    ],
                ],
                'expected' => [
                    'data' => [
                        'defaulted' => ['summary' => 'Plain'],
                        'explicitNull' => ['summary' => null],
                        'provided' => ['summary' => 'Supplied'],
                    ],
                    'add' => ['articles' => [
                        [104, null, 'T', 'Plain', 'draft'],
                        [105, null, 'U', null, 'draft'],
                        [106, null, 'V', 'Supplied', 'draft'],
                    ]],
                ],
            ],
            'A bulk create applies defaults inside supplied spread objects only' => [
                'request' => [
                    'query' => <<<'GRAPHQL'
                        mutation {
                            describeArticles(inputs: [
                                {title: "T", details: {}}
                                {title: "U", details: {summary: null}}
                                {title: "V", details: {summary: "Supplied"}}
                                {title: "W"}
                            ]) { summary }
                        }
                        GRAPHQL,
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['describeArticles' => [
                        ['summary' => 'Plain'],
                        ['summary' => null],
                        ['summary' => 'Supplied'],
                        ['summary' => null],
                    ]],
                    'add' => ['articles' => [
                        [104, null, 'T', 'Plain', 'draft'],
                        [105, null, 'U', null, 'draft'],
                        [106, null, 'V', 'Supplied', 'draft'],
                        [107, null, 'W', null, 'draft'],
                    ]],
                ],
            ],
            'An omitted variable for a nested operation with a default (PHP runs the default, Rust runs nothing)' => [
                'request' => [
                    'query' => 'mutation ($t: CreateTopicsRelation) { createTaggedArticle(input: {title: "T", topics: $t}) { title } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createTaggedArticle' => ['title' => 'T']],
                    'add' => [
                        'articles' => [[104, null, 'T', null, 'draft']],
                        'topics' => [[4, 'auto']],
                        'article_topic' => [[104, 4, null]],
                    ],
                ],
                'rust' => [
                    'data' => ['createTaggedArticle' => ['title' => 'T']],
                    'add' => ['articles' => [[104, null, 'T', null, 'draft']]],
                ],
            ],
            'An omitted argument takes its schema default' => [
                'request' => [
                    'query' => 'mutation { draftArticle(title: "T") { status summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['draftArticle' => ['status' => 'draft', 'summary' => 'Sketch']],
                    'add' => ['articles' => [[104, null, 'T', 'Sketch', 'draft']]],
                ],
            ],
            'Explicit null overrides an argument default in the schema' => [
                'request' => [
                    'query' => 'mutation { draftArticle(title: "T", summary: null) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['draftArticle' => ['summary' => null]],
                    'add' => ['articles' => [[104, null, 'T', null, 'draft']]],
                ],
            ],
        ];
    }
}
