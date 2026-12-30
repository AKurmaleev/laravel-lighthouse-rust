<?php declare(strict_types=1);

namespace Compatibility;

final class WriteCases
{
    /**
     * Writes through mutation directives. Each case lists the response and the rows that change.
     *
     * @return array<string, array{request: array{query: string, variables: array, user?: int}, expected: array, rust?: array}>
     */
    public static function all(): array
    {
        return [
            '@create fills omitted columns with their database defaults' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "New"}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createArticle' => [
                            'id' => '104',
                            'title' => 'New',
                            'summary' => null,
                            'status' => 'draft',
                            'writer' => null,
                        ],
                    ],
                    'add' => ['articles' => [[104, null, 'New', null, 'draft']]],
                ],
            ],
            '@create stores an explicit null in a nullable column' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "New", summary: null}) { id title summary status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createArticle' => ['id' => '104', 'title' => 'New', 'summary' => null, 'status' => 'draft'],
                    ],
                    'add' => ['articles' => [[104, null, 'New', null, 'draft']]],
                ],
            ],
            '@create with explicit null for a column with a default fails without writing' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "New", status: null}) { id title status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Internal server error', 'path' => ['createArticle']]],
                ],
            ],
            '@create without a required input field is rejected before writing (error wording differs)' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {summary: "x"}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [
                        [
                            'message' => 'Field CreateArticleInput.title of required type String! was not provided.',
                            'path' => null,
                        ],
                    ],
                ],
                'rust' => [
                    'data' => null,
                    'errors' => [
                        [
                            'message' => 'Invalid value for argument "input", field "title" of type "String!" is required but not provided',
                            'path' => null,
                        ],
                    ],
                ],
            ],
            '@create with a null variable for a required argument is rejected before writing' => [
                'request' => [
                    'query' => 'mutation ($t: String!) { createTopic(name: $t) { id } }',
                    'variables' => ['t' => null],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [
                        [
                            'message' => 'Variable "$t" of non-null type "String!" must not be null.',
                            'path' => null,
                        ],
                    ],
                ],
            ],
            'A repeated @create field with identical arguments writes once' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "Once"}) { id } createArticle(input: {title: "Once"}) { title } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticle' => ['id' => '104', 'title' => 'Once']],
                    'add' => ['articles' => [[104, null, 'Once', null, 'draft']]],
                ],
            ],
            'Two aliases of @create with identical arguments write two rows' => [
                'request' => [
                    'query' => 'mutation { a: createArticle(input: {title: "Same"}) { id title } b: createArticle(input: {title: "Same"}) { id title } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['a' => ['id' => '104', 'title' => 'Same'], 'b' => ['id' => '105', 'title' => 'Same']],
                    'add' => ['articles' => [[104, null, 'Same', null, 'draft'], [105, null, 'Same', null, 'draft']]],
                ],
            ],
            'A failing alias keeps the rows written before it and stops the mutation' => [
                'request' => [
                    'query' => 'mutation { a: createTopic(name: "kept") { id } b: createTopic(name: "math") { id } c: createTopic(name: "after") { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Internal server error', 'path' => ['b']]],
                    'add' => ['topics' => [[4, 'kept']]],
                ],
            ],
            '@createMany writes each input with its own omitted fields' => [
                'request' => [
                    'query' => 'mutation { createArticles(inputs: [{title: "A"}, {title: "B", summary: "s"}]) { id title summary status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createArticles' => [
                            ['id' => '104', 'title' => 'A', 'summary' => null, 'status' => 'draft'],
                            ['id' => '105', 'title' => 'B', 'summary' => 's', 'status' => 'draft'],
                        ],
                    ],
                    'add' => ['articles' => [[104, null, 'A', null, 'draft'], [105, null, 'B', 's', 'draft']]],
                ],
            ],
            '@createMany with an empty list writes nothing' => [
                'request' => [
                    'query' => 'mutation { createArticles(inputs: []) { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['createArticles' => []]],
            ],
            '@createMany rolls back every input when a nested connect fails (error wording differs)' => [
                'request' => [
                    'query' => 'mutation { createArticles(inputs: [{title: "A"}, {title: "B", writer: {connect: 99}}]) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Cannot connect non-existing Writer 99.', 'path' => ['createArticles']]],
                ],
                'rust' => [
                    'data' => null,
                    'errors' => [['message' => 'No query results for model [Writer] 99', 'path' => ['createArticles']]],
                ],
            ],
            '@createMany runs nested relation operations of each input' => [
                'request' => [
                    'query' => 'mutation { createArticles(inputs: [{title: "A", topics: {connect: [1]}}, {title: "B", writer: {connect: 2}}]) { id writer { id } topics { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createArticles' => [
                            ['id' => '104', 'writer' => null, 'topics' => [['id' => '1']]],
                            ['id' => '105', 'writer' => ['id' => '2'], 'topics' => []],
                        ],
                    ],
                    'add' => [
                        'articles' => [[104, null, 'A', null, 'draft'], [105, 2, 'B', null, 'draft']],
                        'article_topic' => [[104, 1, null]],
                    ],
                ],
            ],
            '@update keeps the values of omitted fields' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, title: "T"}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'title' => 'T',
                            'summary' => 'Gears',
                            'status' => 'published',
                            'writer' => ['id' => '1'],
                        ],
                    ],
                    'add' => ['articles' => [[100, 1, 'T', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            '@update clears a nullable column with explicit null' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, summary: null}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'title' => 'Engines',
                            'summary' => null,
                            'status' => 'published',
                            'writer' => ['id' => '1'],
                        ],
                    ],
                    'add' => ['articles' => [[100, 1, 'Engines', null, 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            '@update with only the ID changes nothing' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'title' => 'Engines',
                            'summary' => 'Gears',
                            'status' => 'published',
                            'writer' => ['id' => '1'],
                        ],
                    ],
                ],
            ],
            '@update with an unknown ID fails without writing (PHP hides the message, Rust names the model)' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 999, title: "T"}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateArticle' => null],
                    'errors' => [['message' => 'Internal server error', 'path' => ['updateArticle']]],
                ],
                'rust' => [
                    'data' => ['updateArticle' => null],
                    'errors' => [['message' => 'No query results for model [Article] 999', 'path' => ['updateArticle']]],
                ],
            ],
            '@update with explicit null for a required column fails without writing' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, title: null}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateArticle' => null],
                    'errors' => [['message' => 'Internal server error', 'path' => ['updateArticle']]],
                ],
            ],
            '@updateMany keeps omitted values and applies explicit null' => [
                'request' => [
                    'query' => 'mutation { updateArticles(inputs: [{id: 101, title: "A"}, {id: 100, summary: null}]) { id title summary status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticles' => [
                            ['id' => '101', 'title' => 'A', 'summary' => null, 'status' => 'draft'],
                            ['id' => '100', 'title' => 'Engines', 'summary' => null, 'status' => 'published'],
                        ],
                    ],
                    'add' => ['articles' => [[100, 1, 'Engines', null, 'published'], [101, 1, 'A', null, 'draft']]],
                    'drop' => [
                        'articles' => [[100, 1, 'Engines', 'Gears', 'published'], [101, 1, 'Notes', null, 'draft']],
                    ],
                ],
            ],
            '@updateMany rolls back earlier rows when a later ID is unknown (PHP hides the message, Rust names the model)' => [
                'request' => [
                    'query' => 'mutation { updateArticles(inputs: [{id: 101, title: "A"}, {id: 999, title: "B"}]) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Internal server error', 'path' => ['updateArticles']]],
                ],
                'rust' => [
                    'data' => null,
                    'errors' => [['message' => 'No query results for model [Article] 999', 'path' => ['updateArticles']]],
                ],
            ],
            '@updateMany applies two inputs for the same row in order' => [
                'request' => [
                    'query' => 'mutation { updateArticles(inputs: [{id: 101, title: "A"}, {id: 101, summary: "S"}]) { id title summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticles' => [
                            ['id' => '101', 'title' => 'A', 'summary' => null],
                            ['id' => '101', 'title' => 'A', 'summary' => 'S'],
                        ],
                    ],
                    'add' => ['articles' => [[101, 1, 'A', 'S', 'draft']]],
                    'drop' => ['articles' => [[101, 1, 'Notes', null, 'draft']]],
                ],
            ],
            '@updateMany runs nested relation operations of each input' => [
                'request' => [
                    'query' => 'mutation { updateArticles(inputs: [{id: 101, topics: {connect: [3]}}]) { id topics { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateArticles' => [['id' => '101', 'topics' => [['id' => '3']]]]],
                    'add' => ['article_topic' => [[101, 3, null]]],
                ],
            ],
            '@upsert without an ID inserts' => [
                'request' => [
                    'query' => 'mutation { upsertArticle(input: {title: "U"}) { id title summary status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'upsertArticle' => ['id' => '104', 'title' => 'U', 'summary' => null, 'status' => 'draft'],
                    ],
                    'add' => ['articles' => [[104, null, 'U', null, 'draft']]],
                ],
            ],
            '@upsert with an unused ID inserts that ID' => [
                'request' => [
                    'query' => 'mutation { upsertArticle(input: {id: 500, title: "U"}) { id title summary status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'upsertArticle' => ['id' => '500', 'title' => 'U', 'summary' => null, 'status' => 'draft'],
                    ],
                    'add' => ['articles' => [[500, null, 'U', null, 'draft']]],
                ],
            ],
            '@upsert with a null ID inserts with a new ID' => [
                'request' => [
                    'query' => 'mutation { upsertArticle(input: {id: null, title: "U"}) { id title summary status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'upsertArticle' => ['id' => '104', 'title' => 'U', 'summary' => null, 'status' => 'draft'],
                    ],
                    'add' => ['articles' => [[104, null, 'U', null, 'draft']]],
                ],
            ],
            '@upsert with an existing ID updates and keeps omitted values' => [
                'request' => [
                    'query' => 'mutation { upsertArticle(input: {id: 100, title: "U"}) { id title summary status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'upsertArticle' => ['id' => '100', 'title' => 'U', 'summary' => 'Gears', 'status' => 'published'],
                    ],
                    'add' => ['articles' => [[100, 1, 'U', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            '@upsert with an existing ID applies explicit null' => [
                'request' => [
                    'query' => 'mutation { upsertArticle(input: {id: 100, title: "U", summary: null}) { id title summary status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'upsertArticle' => ['id' => '100', 'title' => 'U', 'summary' => null, 'status' => 'published'],
                    ],
                    'add' => ['articles' => [[100, 1, 'U', null, 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            '@upsert with identifyingColumns finds the existing row' => [
                'request' => [
                    'query' => 'mutation { upsertTopic(name: "math") { id name } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['upsertTopic' => ['id' => '1', 'name' => 'math']]],
            ],
            '@upsert with identifyingColumns inserts when no row matches' => [
                'request' => [
                    'query' => 'mutation { upsertTopic(name: "music") { id name } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['upsertTopic' => ['id' => '4', 'name' => 'music']],
                    'add' => ['topics' => [[4, 'music']]],
                ],
            ],
            '@upsert with identifyingColumns and an ID updates that row when the column matches none' => [
                'request' => [
                    'query' => 'mutation { upsertTopic(id: 2, name: "music") { id name } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['upsertTopic' => ['id' => '2', 'name' => 'music']],
                    'add' => ['topics' => [[2, 'music']]],
                    'drop' => ['topics' => [[2, 'history']]],
                ],
            ],
            '@upsert with identifyingColumns and the ID of another row (PHP fails, Rust updates the matching row)' => [
                'request' => [
                    'query' => 'mutation { upsertTopic(id: 3, name: "math") { id name } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Internal server error', 'path' => ['upsertTopic']]],
                ],
                'rust' => ['data' => ['upsertTopic' => ['id' => '1', 'name' => 'math']]],
            ],
            'A repeated @upsert field with identical arguments writes once' => [
                'request' => [
                    'query' => 'mutation { upsertTopic(name: "music") { id } upsertTopic(name: "music") { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['upsertTopic' => ['id' => '4']], 'add' => ['topics' => [[4, 'music']]]],
            ],
            'Two aliases of @upsert without an ID insert two rows' => [
                'request' => [
                    'query' => 'mutation { a: upsertArticle(input: {title: "U"}) { id } b: upsertArticle(input: {title: "U"}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['a' => ['id' => '104'], 'b' => ['id' => '105']],
                    'add' => ['articles' => [[104, null, 'U', null, 'draft'], [105, null, 'U', null, 'draft']]],
                ],
            ],
            '@upsert of an existing row keeps an omitted nullable column' => [
                'request' => [
                    'query' => 'mutation { upsertWriter(input: {id: 3, name: "C2"}) { id name bio } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['upsertWriter' => ['id' => '3', 'name' => 'C2', 'bio' => 'Poet']],
                    'add' => ['writers' => [[3, 'C2', 'Poet']]],
                    'drop' => ['writers' => [[3, 'Cleo', 'Poet']]],
                ],
            ],
            '@upsert inserting without a required column fails without writing' => [
                'request' => [
                    'query' => 'mutation { upsertWriter(input: {id: 44, bio: "x"}) { id name bio } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Internal server error', 'path' => ['upsertWriter']]],
                ],
            ],
            '@upsertMany updates and inserts in one mutation' => [
                'request' => [
                    'query' => 'mutation { upsertArticles(inputs: [{id: 101, title: "A"}, {title: "B"}]) { id title summary status } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'upsertArticles' => [
                            ['id' => '101', 'title' => 'A', 'summary' => null, 'status' => 'draft'],
                            ['id' => '104', 'title' => 'B', 'summary' => null, 'status' => 'draft'],
                        ],
                    ],
                    'add' => ['articles' => [[101, 1, 'A', null, 'draft'], [104, null, 'B', null, 'draft']]],
                    'drop' => ['articles' => [[101, 1, 'Notes', null, 'draft']]],
                ],
            ],
            '@upsertMany applies repeated IDs in order' => [
                'request' => [
                    'query' => 'mutation { upsertArticles(inputs: [{title: "B"}, {id: 101, title: "A", summary: "x"}, {id: 101, title: "A"}]) { id title summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'upsertArticles' => [
                            ['id' => '104', 'title' => 'B', 'summary' => null],
                            ['id' => '101', 'title' => 'A', 'summary' => 'x'],
                            ['id' => '101', 'title' => 'A', 'summary' => 'x'],
                        ],
                    ],
                    'add' => ['articles' => [[101, 1, 'A', 'x', 'draft'], [104, null, 'B', null, 'draft']]],
                    'drop' => ['articles' => [[101, 1, 'Notes', null, 'draft']]],
                ],
            ],
            '@upsertMany accepts inputs with and without IDs after an insert' => [
                'request' => [
                    'query' => 'mutation { upsertArticles(inputs: [{title: "B", summary: "s"}, {id: 101, title: "A"}]) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['upsertArticles' => [['id' => '104'], ['id' => '101']]],
                    'add' => ['articles' => [[101, 1, 'A', null, 'draft'], [104, null, 'B', 's', 'draft']]],
                    'drop' => ['articles' => [[101, 1, 'Notes', null, 'draft']]],
                ],
            ],
            'An Int field returns whole decimal text as an integer' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", summary: "12.00"}) { summaryNumber } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticle' => ['summaryNumber' => 12]],
                    'add' => ['articles' => [[104, null, 'N', '12.00', 'draft']]],
                ],
            ],
            'An Int field returns negative whole decimal text as an integer' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", summary: "-3.0"}) { summaryNumber } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticle' => ['summaryNumber' => -3]],
                    'add' => ['articles' => [[104, null, 'N', '-3.0', 'draft']]],
                ],
            ],
            'An Int field rejects fractional decimal text' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", summary: "12.50"}) { summaryNumber } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticle' => ['summaryNumber' => null]],
                    'errors' => [['message' => 'Internal server error', 'path' => ['createArticle', 'summaryNumber']]],
                    'add' => ['articles' => [[104, null, 'N', '12.50', 'draft']]],
                ],
            ],
            'An Int field rejects text above the 32-bit range' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", summary: "2147483648"}) { summaryNumber } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticle' => ['summaryNumber' => null]],
                    'errors' => [['message' => 'Internal server error', 'path' => ['createArticle', 'summaryNumber']]],
                    'add' => ['articles' => [[104, null, 'N', '2147483648', 'draft']]],
                ],
            ],
            'An Int field rejects an integer above the 32-bit range' => [
                'request' => [
                    'query' => 'mutation { upsertArticle(input: {id: 2147483648, title: "N"}) { id idNumber } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['upsertArticle' => ['id' => '2147483648', 'idNumber' => null]],
                    'errors' => [['message' => 'Internal server error', 'path' => ['upsertArticle', 'idNumber']]],
                    'add' => ['articles' => [[2147483648, null, 'N', null, 'draft']]],
                ],
            ],
        ];
    }
}
