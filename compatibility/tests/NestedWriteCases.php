<?php declare(strict_types=1);

namespace Compatibility;

final class NestedWriteCases
{
    /**
     * Writes through relations in nested inputs and @nest.
     *
     * @return array<string, array{request: array{query: string, variables: array, user?: int}, expected: array, rust?: array}>
     */
    public static function all(): array
    {
        return [
            'Nested belongsTo connect on create' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", writer: {connect: 2}}) { id title summary status writer { id name } topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createArticle' => [
                            'id' => '104',
                            'title' => 'N',
                            'summary' => null,
                            'status' => 'draft',
                            'writer' => ['id' => '2', 'name' => 'Brian'],
                            'topics' => [],
                        ],
                    ],
                    'add' => ['articles' => [[104, 2, 'N', null, 'draft']]],
                ],
            ],
            'Nested belongsTo connect to a missing row fails without writing (error wording differs)' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", writer: {connect: 99}}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Cannot connect non-existing Writer 99.', 'path' => ['createArticle']]],
                ],
                'rust' => [
                    'data' => null,
                    'errors' => [['message' => 'No query results for model [Writer] 99', 'path' => ['createArticle']]],
                ],
            ],
            'Nested belongsTo connect with null leaves the relation empty' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", writer: {connect: null}}) { id writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticle' => ['id' => '104', 'writer' => null]],
                    'add' => ['articles' => [[104, null, 'N', null, 'draft']]],
                ],
            ],
            'Nested belongsTo create writes the parent first' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", writer: {create: {name: "Dee", bio: "new"}}}) { id title summary status writer { id name } topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createArticle' => [
                            'id' => '104',
                            'title' => 'N',
                            'summary' => null,
                            'status' => 'draft',
                            'writer' => ['id' => '4', 'name' => 'Dee'],
                            'topics' => [],
                        ],
                    ],
                    'add' => ['writers' => [[4, 'Dee', 'new']], 'articles' => [[104, 4, 'N', null, 'draft']]],
                ],
            ],
            'A null nested belongsTo input leaves the relation empty' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", writer: null}) { id writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticle' => ['id' => '104', 'writer' => null]],
                    'add' => ['articles' => [[104, null, 'N', null, 'draft']]],
                ],
            ],
            'A failing nested create rolls back the related row and the article' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", writer: {create: {name: "Dee"}}, topics: {create: [{name: "math"}]}}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Internal server error', 'path' => ['createArticle']]],
                ],
            ],
            'Nested belongsTo connect on update replaces the parent' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, writer: {connect: 3}}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'title' => 'Engines',
                            'summary' => 'Gears',
                            'status' => 'published',
                            'writer' => ['id' => '3'],
                        ],
                    ],
                    'add' => ['articles' => [[100, 3, 'Engines', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'Nested belongsTo connect to a missing row rolls back the update (error wording differs)' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, title: "T", writer: {connect: 99}}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateArticle' => null],
                    'errors' => [['message' => 'Cannot connect non-existing Writer 99.', 'path' => ['updateArticle']]],
                ],
                'rust' => [
                    'data' => ['updateArticle' => null],
                    'errors' => [['message' => 'No query results for model [Writer] 99', 'path' => ['updateArticle']]],
                ],
            ],
            'Nested belongsTo create on update links the new row' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 103, writer: {create: {name: "Dee"}}}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '103',
                            'title' => 'Orphan',
                            'summary' => null,
                            'status' => 'draft',
                            'writer' => ['id' => '4'],
                        ],
                    ],
                    'add' => ['writers' => [[4, 'Dee', null]], 'articles' => [[103, 4, 'Orphan', null, 'draft']]],
                    'drop' => ['articles' => [[103, null, 'Orphan', null, 'draft']]],
                ],
            ],
            'Nested belongsTo update edits the current parent' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, writer: {update: {id: 1, bio: "edited"}}}) { id title summary status writer { id } } }',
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
                    'add' => ['writers' => [[1, 'Ada', 'edited']]],
                    'drop' => ['writers' => [[1, 'Ada', 'Analyst']]],
                ],
            ],
            'Nested belongsTo update of another row links the article to it' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, writer: {update: {id: 2, bio: "edited"}}}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'title' => 'Engines',
                            'summary' => 'Gears',
                            'status' => 'published',
                            'writer' => ['id' => '2'],
                        ],
                    ],
                    'add' => [
                        'writers' => [[2, 'Brian', 'edited']],
                        'articles' => [[100, 2, 'Engines', 'Gears', 'published']],
                    ],
                    'drop' => [
                        'writers' => [[2, 'Brian', null]],
                        'articles' => [[100, 1, 'Engines', 'Gears', 'published']],
                    ],
                ],
            ],
            'Nested belongsTo disconnect clears the foreign key' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, writer: {disconnect: true}}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'title' => 'Engines',
                            'summary' => 'Gears',
                            'status' => 'published',
                            'writer' => null,
                        ],
                    ],
                    'add' => ['articles' => [[100, null, 'Engines', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'Nested belongsTo disconnect false keeps the foreign key' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, writer: {disconnect: false}}) { id title summary status writer { id } } }',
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
            'Nested belongsTo delete removes the parent row' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 102, writer: {delete: true}}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '102',
                            'title' => 'Compilers',
                            'summary' => 'Passes',
                            'status' => 'draft',
                            'writer' => null,
                        ],
                    ],
                    'add' => ['articles' => [[102, null, 'Compilers', 'Passes', 'draft']]],
                    'drop' => [
                        'writers' => [[2, 'Brian', null]],
                        'articles' => [[102, 2, 'Compilers', 'Passes', 'draft']],
                    ],
                ],
            ],
            'Nested belongsTo delete false keeps the parent row' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 102, writer: {delete: false}}) { id title summary status writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '102',
                            'title' => 'Compilers',
                            'summary' => 'Passes',
                            'status' => 'draft',
                            'writer' => ['id' => '2'],
                        ],
                    ],
                ],
            ],
            'Nested belongsTo disconnect wins over connect' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, writer: {connect: 2, disconnect: true}}) { writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateArticle' => ['writer' => null]],
                    'add' => ['articles' => [[100, null, 'Engines', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'Nested belongsToMany create attaches new rows' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", topics: {create: [{name: "a"}, {name: "b"}]}}) { id title summary status writer { id name } topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createArticle' => [
                            'id' => '104',
                            'title' => 'N',
                            'summary' => null,
                            'status' => 'draft',
                            'writer' => null,
                            'topics' => [
                                ['id' => '4', 'name' => 'a', 'pivot' => ['weight' => null]],
                                ['id' => '5', 'name' => 'b', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                    'add' => [
                        'articles' => [[104, null, 'N', null, 'draft']],
                        'topics' => [[4, 'a'], [5, 'b']],
                        'article_topic' => [[104, 4, null], [104, 5, null]],
                    ],
                ],
            ],
            'Nested belongsToMany connect attaches existing rows' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", topics: {connect: [3, 1]}}) { id title summary status writer { id name } topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createArticle' => [
                            'id' => '104',
                            'title' => 'N',
                            'summary' => null,
                            'status' => 'draft',
                            'writer' => null,
                            'topics' => [
                                ['id' => '1', 'name' => 'math', 'pivot' => ['weight' => null]],
                                ['id' => '3', 'name' => 'poetry', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                    'add' => [
                        'articles' => [[104, null, 'N', null, 'draft']],
                        'article_topic' => [[104, 1, null], [104, 3, null]],
                    ],
                ],
            ],
            'Nested belongsToMany sync on create' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", topics: {sync: [2]}}) { id title summary status writer { id name } topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createArticle' => [
                            'id' => '104',
                            'title' => 'N',
                            'summary' => null,
                            'status' => 'draft',
                            'writer' => null,
                            'topics' => [['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]]],
                        ],
                    ],
                    'add' => ['articles' => [[104, null, 'N', null, 'draft']], 'article_topic' => [[104, 2, null]]],
                ],
            ],
            'Nested belongsToMany create and sync in one input (Rust detaches the created row)' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", topics: {create: [{name: "a"}], sync: [2]}}) { id title summary status writer { id name } topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createArticle' => [
                            'id' => '104',
                            'title' => 'N',
                            'summary' => null,
                            'status' => 'draft',
                            'writer' => null,
                            'topics' => [
                                ['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]],
                                ['id' => '4', 'name' => 'a', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                    'add' => [
                        'articles' => [[104, null, 'N', null, 'draft']],
                        'topics' => [[4, 'a']],
                        'article_topic' => [[104, 2, null], [104, 4, null]],
                    ],
                ],
                'rust' => [
                    'data' => [
                        'createArticle' => [
                            'id' => '104',
                            'title' => 'N',
                            'summary' => null,
                            'status' => 'draft',
                            'writer' => null,
                            'topics' => [['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]]],
                        ],
                    ],
                    'add' => [
                        'articles' => [[104, null, 'N', null, 'draft']],
                        'topics' => [[4, 'a']],
                        'article_topic' => [[104, 2, null]],
                    ],
                ],
            ],
            'Nested belongsToMany sync keeps the pivot values of kept rows' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {sync: [3, 1]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'topics' => [
                                ['id' => '1', 'name' => 'math', 'pivot' => ['weight' => 5]],
                                ['id' => '3', 'name' => 'poetry', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                    'add' => ['article_topic' => [[100, 3, null]]],
                    'drop' => ['article_topic' => [[100, 2, null]]],
                ],
            ],
            'Nested belongsToMany sync with an empty list detaches all rows' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {sync: []}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateArticle' => ['id' => '100', 'topics' => []]],
                    'drop' => ['article_topic' => [[100, 1, 5], [100, 2, null]]],
                ],
            ],
            'Nested belongsToMany syncWithoutDetaching adds missing rows' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {syncWithoutDetaching: [1, 3]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'topics' => [
                                ['id' => '1', 'name' => 'math', 'pivot' => ['weight' => 5]],
                                ['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]],
                                ['id' => '3', 'name' => 'poetry', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                    'add' => ['article_topic' => [[100, 3, null]]],
                ],
            ],
            'Nested belongsToMany connect adds a row' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {connect: [3]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'topics' => [
                                ['id' => '1', 'name' => 'math', 'pivot' => ['weight' => 5]],
                                ['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]],
                                ['id' => '3', 'name' => 'poetry', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                    'add' => ['article_topic' => [[100, 3, null]]],
                ],
            ],
            'Nested belongsToMany connect of an attached row (PHP fails, Rust ignores it)' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {connect: [1]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateArticle' => null],
                    'errors' => [['message' => 'Internal server error', 'path' => ['updateArticle']]],
                ],
                'rust' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'topics' => [
                                ['id' => '1', 'name' => 'math', 'pivot' => ['weight' => 5]],
                                ['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                ],
            ],
            'Nested belongsToMany disconnect ignores rows that are not attached' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {disconnect: [1, 3]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'topics' => [['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]]],
                        ],
                    ],
                    'drop' => ['article_topic' => [[100, 1, 5]]],
                ],
            ],
            'Nested belongsToMany delete detaches and removes an attached row' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {delete: [1]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'topics' => [['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]]],
                        ],
                    ],
                    'drop' => ['topics' => [[1, 'math']], 'article_topic' => [[100, 1, 5]]],
                ],
            ],
            'Nested belongsToMany delete of an unattached row' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {delete: [3]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'topics' => [
                                ['id' => '1', 'name' => 'math', 'pivot' => ['weight' => 5]],
                                ['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                    'drop' => ['topics' => [[3, 'poetry']]],
                ],
            ],
            'Nested belongsToMany create on update' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 101, topics: {create: [{name: "x"}]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '101',
                            'topics' => [['id' => '4', 'name' => 'x', 'pivot' => ['weight' => null]]],
                        ],
                    ],
                    'add' => ['topics' => [[4, 'x']], 'article_topic' => [[101, 4, null]]],
                ],
            ],
            'Nested belongsToMany update edits an attached row' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {update: [{id: 1, name: "maths"}]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'topics' => [
                                ['id' => '1', 'name' => 'maths', 'pivot' => ['weight' => 5]],
                                ['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                    'add' => ['topics' => [[1, 'maths']]],
                    'drop' => ['topics' => [[1, 'math']]],
                ],
            ],
            'Nested belongsToMany update of an unattached row (PHP also attaches it, Rust does not)' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 101, topics: {update: [{id: 3, name: "verse"}]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '101',
                            'topics' => [['id' => '3', 'name' => 'verse', 'pivot' => ['weight' => null]]],
                        ],
                    ],
                    'add' => ['topics' => [[3, 'verse']], 'article_topic' => [[101, 3, null]]],
                    'drop' => ['topics' => [[3, 'poetry']]],
                ],
                'rust' => [
                    'data' => ['updateArticle' => ['id' => '101', 'topics' => []]],
                    'add' => ['topics' => [[3, 'verse']]],
                    'drop' => ['topics' => [[3, 'poetry']]],
                ],
            ],
            'Nested belongsToMany update of an unknown ID fails without writing (PHP hides the message, Rust names the model)' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {update: [{id: 99, name: "n"}]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateArticle' => null],
                    'errors' => [['message' => 'Internal server error', 'path' => ['updateArticle']]],
                ],
                'rust' => [
                    'data' => ['updateArticle' => null],
                    'errors' => [['message' => 'No query results for model [Topic]', 'path' => ['updateArticle']]],
                ],
            ],
            'Nested belongsToMany create and sync on update (Rust detaches the created row)' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {create: [{name: "x"}], sync: [2]}}) { id topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'topics' => [
                                ['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]],
                                ['id' => '4', 'name' => 'x', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                    'add' => ['topics' => [[4, 'x']], 'article_topic' => [[100, 4, null]]],
                    'drop' => ['article_topic' => [[100, 1, 5]]],
                ],
                'rust' => [
                    'data' => [
                        'updateArticle' => [
                            'id' => '100',
                            'topics' => [['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]]],
                        ],
                    ],
                    'add' => ['topics' => [[4, 'x']]],
                    'drop' => ['article_topic' => [[100, 1, 5]]],
                ],
            ],
            'Nested belongsToMany connect then disconnect of the same ID' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {connect: [3], disconnect: [3]}}) { topics { id } } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['updateArticle' => ['topics' => [['id' => '1'], ['id' => '2']]]]],
            ],
            'Nested belongsToMany disconnect then connect of the same ID (PHP leaves it detached, Rust attached)' => [
                'request' => [
                    'query' => 'mutation { updateArticle(input: {id: 100, topics: {disconnect: [3], connect: [3]}}) { topics { id } } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['updateArticle' => ['topics' => [['id' => '1'], ['id' => '2']]]]],
                'rust' => [
                    'data' => ['updateArticle' => ['topics' => [['id' => '1'], ['id' => '2'], ['id' => '3']]]],
                    'add' => ['article_topic' => [[100, 3, null]]],
                ],
            ],
            'Nested belongsToMany connect stores pivot values' => [
                'request' => [
                    'query' => 'mutation { weighArticle(input: {id: 101, topics: {connect: [{id: 1, weight: 7}, {id: 2, weight: 3}]}}) { id topics { id pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'weighArticle' => [
                            'id' => '101',
                            'topics' => [
                                ['id' => '1', 'pivot' => ['weight' => 7]],
                                ['id' => '2', 'pivot' => ['weight' => 3]],
                            ],
                        ],
                    ],
                    'add' => ['article_topic' => [[101, 1, 7], [101, 2, 3]]],
                ],
            ],
            'Nested belongsToMany connect with a pivot value on only one row (PHP fails, Rust writes both rows)' => [
                'request' => [
                    'query' => 'mutation { weighArticle(input: {id: 101, topics: {connect: [{id: 1, weight: 7}, {id: 2}]}}) { id topics { id pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['weighArticle' => null],
                    'errors' => [['message' => 'Internal server error', 'path' => ['weighArticle']]],
                ],
                'rust' => [
                    'data' => [
                        'weighArticle' => [
                            'id' => '101',
                            'topics' => [
                                ['id' => '1', 'pivot' => ['weight' => 7]],
                                ['id' => '2', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                    'add' => ['article_topic' => [[101, 1, 7], [101, 2, null]]],
                ],
            ],
            'Nested belongsToMany sync writes new pivot values to attached rows (Rust keeps the old value)' => [
                'request' => [
                    'query' => 'mutation { weighArticle(input: {id: 100, topics: {sync: [{id: 1, weight: 9}, {id: 3, weight: 2}]}}) { id topics { id pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'weighArticle' => [
                            'id' => '100',
                            'topics' => [
                                ['id' => '1', 'pivot' => ['weight' => 9]],
                                ['id' => '3', 'pivot' => ['weight' => 2]],
                            ],
                        ],
                    ],
                    'add' => ['article_topic' => [[100, 1, 9], [100, 3, 2]]],
                    'drop' => ['article_topic' => [[100, 1, 5], [100, 2, null]]],
                ],
                'rust' => [
                    'data' => [
                        'weighArticle' => [
                            'id' => '100',
                            'topics' => [
                                ['id' => '1', 'pivot' => ['weight' => 5]],
                                ['id' => '3', 'pivot' => ['weight' => 2]],
                            ],
                        ],
                    ],
                    'add' => ['article_topic' => [[100, 3, 2]]],
                    'drop' => ['article_topic' => [[100, 2, null]]],
                ],
            ],
            'Nested belongsToMany sync without pivot values keeps them' => [
                'request' => [
                    'query' => 'mutation { weighArticle(input: {id: 100, topics: {sync: [{id: 1}]}}) { id topics { id pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'weighArticle' => ['id' => '100', 'topics' => [['id' => '1', 'pivot' => ['weight' => 5]]]],
                    ],
                    'drop' => ['article_topic' => [[100, 2, null]]],
                ],
            ],
            'Nested belongsToMany syncWithoutDetaching writes new pivot values (Rust keeps the old value)' => [
                'request' => [
                    'query' => 'mutation { weighArticle(input: {id: 100, topics: {syncWithoutDetaching: [{id: 2, weight: 4}]}}) { id topics { id pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'weighArticle' => [
                            'id' => '100',
                            'topics' => [
                                ['id' => '1', 'pivot' => ['weight' => 5]],
                                ['id' => '2', 'pivot' => ['weight' => 4]],
                            ],
                        ],
                    ],
                    'add' => ['article_topic' => [[100, 2, 4]]],
                    'drop' => ['article_topic' => [[100, 2, null]]],
                ],
                'rust' => [
                    'data' => [
                        'weighArticle' => [
                            'id' => '100',
                            'topics' => [
                                ['id' => '1', 'pivot' => ['weight' => 5]],
                                ['id' => '2', 'pivot' => ['weight' => null]],
                            ],
                        ],
                    ],
                ],
            ],
            'Nested morphMany create sets the morph columns' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "N", images: {create: [{url: "a.png"}, {url: "b.png"}]}}) { id images { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createArticle' => [
                            'id' => '104',
                            'images' => [['id' => '903', 'url' => 'a.png'], ['id' => '904', 'url' => 'b.png']],
                        ],
                    ],
                    'add' => [
                        'articles' => [[104, null, 'N', null, 'draft']],
                        'images' => [[903, 'a.png', 104, 'article'], [904, 'b.png', 104, 'article']],
                    ],
                ],
            ],
            'Nested hasMany, hasOne and morphOne create' => [
                'request' => [
                    'query' => 'mutation { createWriter(input: {name: "Dee", articles: {create: [{title: "A"}, {title: "B"}]}, profile: {create: {motto: "m"}}, avatar: {create: {url: "dee.png"}}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createWriter' => [
                            'id' => '4',
                            'name' => 'Dee',
                            'bio' => null,
                            'articles' => [['id' => '104', 'title' => 'A'], ['id' => '105', 'title' => 'B']],
                            'profile' => ['id' => '21', 'motto' => 'm'],
                            'avatar' => ['id' => '903', 'url' => 'dee.png'],
                        ],
                    ],
                    'add' => [
                        'writers' => [[4, 'Dee', null]],
                        'profiles' => [[21, 4, 'm']],
                        'articles' => [[104, 4, 'A', null, 'draft'], [105, 4, 'B', null, 'draft']],
                        'images' => [[903, 'dee.png', 4, 'writer']],
                    ],
                ],
            ],
            'Nested hasMany connect moves rows to the new parent' => [
                'request' => [
                    'query' => 'mutation { createWriter(input: {name: "Dee", articles: {connect: [103, 100]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createWriter' => [
                            'id' => '4',
                            'name' => 'Dee',
                            'bio' => null,
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '103', 'title' => 'Orphan']],
                            'profile' => null,
                            'avatar' => null,
                        ],
                    ],
                    'add' => [
                        'writers' => [[4, 'Dee', null]],
                        'articles' => [[100, 4, 'Engines', 'Gears', 'published'], [103, 4, 'Orphan', null, 'draft']],
                    ],
                    'drop' => [
                        'articles' => [[100, 1, 'Engines', 'Gears', 'published'], [103, null, 'Orphan', null, 'draft']],
                    ],
                ],
            ],
            'Nested hasMany connect of an unknown ID is ignored' => [
                'request' => [
                    'query' => 'mutation { createWriter(input: {name: "Dee", articles: {connect: [999]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createWriter' => [
                            'id' => '4',
                            'name' => 'Dee',
                            'bio' => null,
                            'articles' => [],
                            'profile' => null,
                            'avatar' => null,
                        ],
                    ],
                    'add' => ['writers' => [[4, 'Dee', null]]],
                ],
            ],
            'Nested hasMany upsert inserts under the new parent' => [
                'request' => [
                    'query' => 'mutation { createWriter(input: {name: "Dee", articles: {upsert: [{title: "fresh"}]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createWriter' => [
                            'id' => '4',
                            'name' => 'Dee',
                            'bio' => null,
                            'articles' => [['id' => '104', 'title' => 'fresh']],
                            'profile' => null,
                            'avatar' => null,
                        ],
                    ],
                    'add' => ['writers' => [[4, 'Dee', null]], 'articles' => [[104, 4, 'fresh', null, 'draft']]],
                ],
            ],
            'Nested writes two relations deep' => [
                'request' => [
                    'query' => 'mutation { createWriter(input: {name: "Dee", articles: {create: [{title: "A", topics: {create: [{name: "deep"}], connect: [1]}}]}}) { id articles { title topics { name } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createWriter' => [
                            'id' => '4',
                            'articles' => [['title' => 'A', 'topics' => [['name' => 'math'], ['name' => 'deep']]]],
                        ],
                    ],
                    'add' => [
                        'writers' => [[4, 'Dee', null]],
                        'articles' => [[104, 4, 'A', null, 'draft']],
                        'topics' => [[4, 'deep']],
                        'article_topic' => [[104, 1, null], [104, 4, null]],
                    ],
                ],
            ],
            'A failure two relations deep rolls back every row' => [
                'request' => [
                    'query' => 'mutation { createWriter(input: {name: "Dee", articles: {create: [{title: "A"}, {title: "B", topics: {create: [{name: "poetry"}]}}]}}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Internal server error', 'path' => ['createWriter']]],
                ],
            ],
            'Nested hasMany create on update' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 2, articles: {create: [{title: "A"}]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '2',
                            'name' => 'Brian',
                            'bio' => null,
                            'articles' => [['id' => '102', 'title' => 'Compilers'], ['id' => '104', 'title' => 'A']],
                            'profile' => ['id' => '20', 'motto' => null],
                            'avatar' => null,
                        ],
                    ],
                    'add' => ['articles' => [[104, 2, 'A', null, 'draft']]],
                ],
            ],
            'Nested hasMany update edits the parent\'s row' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: {update: [{id: 101, title: "edited"}]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'edited']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['articles' => [[101, 1, 'edited', null, 'draft']]],
                    'drop' => ['articles' => [[101, 1, 'Notes', null, 'draft']]],
                ],
            ],
            'Nested hasMany update of another parent\'s row (PHP moves it to this parent, Rust leaves it with its owner)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: {update: [{id: 102, title: "edited"}]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [
                                ['id' => '100', 'title' => 'Engines'],
                                ['id' => '101', 'title' => 'Notes'],
                                ['id' => '102', 'title' => 'edited'],
                            ],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['articles' => [[102, 1, 'edited', 'Passes', 'draft']]],
                    'drop' => ['articles' => [[102, 2, 'Compilers', 'Passes', 'draft']]],
                ],
                'rust' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['articles' => [[102, 2, 'edited', 'Passes', 'draft']]],
                    'drop' => ['articles' => [[102, 2, 'Compilers', 'Passes', 'draft']]],
                ],
            ],
            'Nested hasMany update of an unknown ID rolls back the parent\'s change (PHP hides the message, Rust names the model)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, name: "Z", articles: {update: [{id: 999, title: "edited"}]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateWriter' => null],
                    'errors' => [['message' => 'Internal server error', 'path' => ['updateWriter']]],
                ],
                'rust' => [
                    'data' => ['updateWriter' => null],
                    'errors' => [['message' => 'No query results for model [Article]', 'path' => ['updateWriter']]],
                ],
            ],
            'Nested hasMany upsert updates and inserts' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: {upsert: [{id: 101, title: "edited"}, {title: "fresh"}]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [
                                ['id' => '100', 'title' => 'Engines'],
                                ['id' => '101', 'title' => 'edited'],
                                ['id' => '104', 'title' => 'fresh'],
                            ],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['articles' => [[101, 1, 'edited', null, 'draft'], [104, 1, 'fresh', null, 'draft']]],
                    'drop' => ['articles' => [[101, 1, 'Notes', null, 'draft']]],
                ],
            ],
            'Nested hasMany upsert of another parent\'s row (PHP takes it over, Rust refuses)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: {upsert: [{id: 102, title: "taken"}]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [
                                ['id' => '100', 'title' => 'Engines'],
                                ['id' => '101', 'title' => 'Notes'],
                                ['id' => '102', 'title' => 'taken'],
                            ],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['articles' => [[102, 1, 'taken', 'Passes', 'draft']]],
                    'drop' => ['articles' => [[102, 2, 'Compilers', 'Passes', 'draft']]],
                ],
                'rust' => [
                    'data' => ['updateWriter' => null],
                    'errors' => [
                        [
                            'message' => 'The Article 102 belongs to another parent and cannot be upserted through this relation.',
                            'path' => ['updateWriter'],
                        ],
                    ],
                ],
            ],
            'Nested hasMany connect of an unowned row' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 2, articles: {connect: [103]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '2',
                            'name' => 'Brian',
                            'bio' => null,
                            'articles' => [['id' => '102', 'title' => 'Compilers'], ['id' => '103', 'title' => 'Orphan']],
                            'profile' => ['id' => '20', 'motto' => null],
                            'avatar' => null,
                        ],
                    ],
                    'add' => ['articles' => [[103, 2, 'Orphan', null, 'draft']]],
                    'drop' => ['articles' => [[103, null, 'Orphan', null, 'draft']]],
                ],
            ],
            'Nested hasMany connect moves another parent\'s row' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 2, articles: {connect: [100]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '2',
                            'name' => 'Brian',
                            'bio' => null,
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '102', 'title' => 'Compilers']],
                            'profile' => ['id' => '20', 'motto' => null],
                            'avatar' => null,
                        ],
                    ],
                    'add' => ['articles' => [[100, 2, 'Engines', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            'Nested hasMany disconnect clears the foreign key' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: {disconnect: [101]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['articles' => [[101, null, 'Notes', null, 'draft']]],
                    'drop' => ['articles' => [[101, 1, 'Notes', null, 'draft']]],
                ],
            ],
            'Nested hasMany disconnect of another parent\'s row (PHP disconnects it, Rust does not)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: {disconnect: [102]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['articles' => [[102, null, 'Compilers', 'Passes', 'draft']]],
                    'drop' => ['articles' => [[102, 2, 'Compilers', 'Passes', 'draft']]],
                ],
                'rust' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                ],
            ],
            'Nested hasMany disconnect and connect of the same ID (PHP disconnects it, Rust keeps it)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: {disconnect: [101], connect: [101]}}) { articles { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateWriter' => ['articles' => [['id' => '100']]]],
                    'add' => ['articles' => [[101, null, 'Notes', null, 'draft']]],
                    'drop' => ['articles' => [[101, 1, 'Notes', null, 'draft']]],
                ],
                'rust' => ['data' => ['updateWriter' => ['articles' => [['id' => '100'], ['id' => '101']]]]],
            ],
            'Nested hasMany delete removes the parent\'s row' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: {delete: [101]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'drop' => ['articles' => [[101, 1, 'Notes', null, 'draft']]],
                ],
            ],
            'Nested hasMany delete of another parent\'s row (PHP deletes it, Rust does not)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: {delete: [102]}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'drop' => ['articles' => [[102, 2, 'Compilers', 'Passes', 'draft']]],
                ],
                'rust' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                ],
            ],
            'Nested hasMany delete with an empty list removes nothing' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: {delete: []}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                ],
            ],
            'Nested hasMany delete and update of the same ID (PHP deletes it, Rust fails on the update)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: {delete: [101], update: [{id: 101, title: "x"}]}}) { articles { id title } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateWriter' => ['articles' => [['id' => '100', 'title' => 'Engines']]]],
                    'drop' => ['articles' => [[101, 1, 'Notes', null, 'draft']]],
                ],
                'rust' => [
                    'data' => ['updateWriter' => null],
                    'errors' => [['message' => 'No query results for model [Article]', 'path' => ['updateWriter']]],
                ],
            ],
            'A null nested hasMany input on update (PHP fails, Rust ignores it)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, articles: null}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateWriter' => null],
                    'errors' => [['message' => 'Internal server error', 'path' => ['updateWriter']]],
                ],
                'rust' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                ],
            ],
            'Nested hasOne create for a parent without a related row' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 3, profile: {create: {motto: "m"}}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '3',
                            'name' => 'Cleo',
                            'bio' => 'Poet',
                            'articles' => [],
                            'profile' => ['id' => '21', 'motto' => 'm'],
                            'avatar' => null,
                        ],
                    ],
                    'add' => ['profiles' => [[21, 3, 'm']]],
                ],
            ],
            'Nested hasOne create when a related row already exists (PHP refuses, Rust adds a second row)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, profile: {create: {motto: "m"}}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateWriter' => null],
                    'errors' => [
                        [
                            'message' => 'Cannot create a related model: a Profile already exists for this Writer. Use upsert to modify the existing model.',
                            'path' => ['updateWriter'],
                        ],
                    ],
                ],
                'rust' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['profiles' => [[21, 1, 'm']]],
                ],
            ],
            'Nested hasOne update edits the related row' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, profile: {update: {id: 10, motto: "u"}}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'u'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['profiles' => [[10, 1, 'u']]],
                    'drop' => ['profiles' => [[10, 1, 'Count on it']]],
                ],
            ],
            'Nested hasOne update of another parent\'s row (PHP moves it to this parent, Rust edits it in place)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, profile: {update: {id: 20, motto: "u"}}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['profiles' => [[20, 1, 'u']]],
                    'drop' => ['profiles' => [[20, 2, null]]],
                ],
                'rust' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['profiles' => [[20, 2, 'u']]],
                    'drop' => ['profiles' => [[20, 2, null]]],
                ],
            ],
            'Nested hasOne upsert inserts when there is no related row' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 3, profile: {upsert: {motto: "u"}}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '3',
                            'name' => 'Cleo',
                            'bio' => 'Poet',
                            'articles' => [],
                            'profile' => ['id' => '21', 'motto' => 'u'],
                            'avatar' => null,
                        ],
                    ],
                    'add' => ['profiles' => [[21, 3, 'u']]],
                ],
            ],
            'Nested hasOne upsert without an ID updates the related row (Rust adds a second row)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, profile: {upsert: {motto: "u"}}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'u'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['profiles' => [[10, 1, 'u']]],
                    'drop' => ['profiles' => [[10, 1, 'Count on it']]],
                ],
                'rust' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['profiles' => [[21, 1, 'u']]],
                ],
            ],
            'Nested hasOne upsert with another parent\'s ID fails without writing (error wording differs)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, profile: {upsert: {id: 20, motto: "u"}}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateWriter' => null],
                    'errors' => [
                        [
                            'message' => 'Cannot upsert a related model: the Profile of this Writer has a different ID than 20. To modify the Profile, omit the ID or use its own. To replace it, delete it in a separate mutation first, then create the new one.',
                            'path' => ['updateWriter'],
                        ],
                    ],
                ],
                'rust' => [
                    'data' => ['updateWriter' => null],
                    'errors' => [
                        [
                            'message' => 'The Profile 20 belongs to another parent and cannot be upserted through this relation.',
                            'path' => ['updateWriter'],
                        ],
                    ],
                ],
            ],
            'Nested hasOne delete removes the related row' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, profile: {delete: 10}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => null,
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'drop' => ['profiles' => [[10, 1, 'Count on it']]],
                ],
            ],
            'Nested hasOne delete with another parent\'s ID (PHP deletes it, Rust does not)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, profile: {delete: 20}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'drop' => ['profiles' => [[20, 2, null]]],
                ],
                'rust' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                ],
            ],
            'Nested morphOne create for a parent without a related row' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 2, avatar: {create: {url: "b.png"}}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '2',
                            'name' => 'Brian',
                            'bio' => null,
                            'articles' => [['id' => '102', 'title' => 'Compilers']],
                            'profile' => ['id' => '20', 'motto' => null],
                            'avatar' => ['id' => '903', 'url' => 'b.png'],
                        ],
                    ],
                    'add' => ['images' => [[903, 'b.png', 2, 'writer']]],
                ],
            ],
            'Nested morphOne upsert without an ID updates the related row (Rust adds a second row)' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, avatar: {upsert: {url: "new.png"}}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'new.png'],
                        ],
                    ],
                    'add' => ['images' => [[900, 'new.png', 1, 'writer']]],
                    'drop' => ['images' => [[900, 'ada.png', 1, 'writer']]],
                ],
                'rust' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => ['id' => '900', 'url' => 'ada.png'],
                        ],
                    ],
                    'add' => ['images' => [[903, 'new.png', 1, 'writer']]],
                ],
            ],
            'Nested morphOne delete removes the related row' => [
                'request' => [
                    'query' => 'mutation { updateWriter(input: {id: 1, avatar: {delete: 900}}) { id name bio articles { id title } profile { id motto } avatar { id url } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateWriter' => [
                            'id' => '1',
                            'name' => 'Ada',
                            'bio' => 'Analyst',
                            'articles' => [['id' => '100', 'title' => 'Engines'], ['id' => '101', 'title' => 'Notes']],
                            'profile' => ['id' => '10', 'motto' => 'Count on it'],
                            'avatar' => null,
                        ],
                    ],
                    'drop' => ['images' => [[900, 'ada.png', 1, 'writer']]],
                ],
            ],
            'Nested morphTo connect on create' => [
                'request' => [
                    'query' => 'mutation { createImage(input: {url: "n.png", imageable: {connect: {type: "article", id: 101}}}) { id url imageable { __typename ... on Writer { id name } ... on Article { id title } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createImage' => [
                            'id' => '903',
                            'url' => 'n.png',
                            'imageable' => ['__typename' => 'Article', 'id' => '101', 'title' => 'Notes'],
                        ],
                    ],
                    'add' => ['images' => [[903, 'n.png', 101, 'article']]],
                ],
            ],
            'Nested morphTo connect with a type that is not a morph alias (PHP refuses, Rust accepts the type name)' => [
                'request' => [
                    'query' => 'mutation { createImage(input: {url: "n.png", imageable: {connect: {type: "Article", id: 101}}}) { id url imageable { __typename ... on Writer { id name } ... on Article { id title } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [
                        [
                            'message' => 'The morph type Article does not resolve to a model class.',
                            'path' => ['createImage'],
                        ],
                    ],
                ],
                'rust' => [
                    'data' => [
                        'createImage' => [
                            'id' => '903',
                            'url' => 'n.png',
                            'imageable' => ['__typename' => 'Article', 'id' => '101', 'title' => 'Notes'],
                        ],
                    ],
                    'add' => ['images' => [[903, 'n.png', 101, 'article']]],
                ],
            ],
            'Nested morphTo connect to a missing row (PHP refuses, Rust stores a dangling key)' => [
                'request' => [
                    'query' => 'mutation { createImage(input: {url: "n.png", imageable: {connect: {type: "article", id: 999}}}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Cannot connect non-existing Article 999.', 'path' => ['createImage']]],
                ],
                'rust' => [
                    'data' => ['createImage' => ['id' => '903']],
                    'add' => ['images' => [[903, 'n.png', 999, 'article']]],
                ],
            ],
            'Nested morphTo connect on update replaces both columns' => [
                'request' => [
                    'query' => 'mutation { updateImage(input: {id: 900, imageable: {connect: {type: "writer", id: 3}}}) { id url imageable { __typename ... on Writer { id name } ... on Article { id title } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'updateImage' => [
                            'id' => '900',
                            'url' => 'ada.png',
                            'imageable' => ['__typename' => 'Writer', 'id' => '3', 'name' => 'Cleo'],
                        ],
                    ],
                    'add' => ['images' => [[900, 'ada.png', 3, 'writer']]],
                    'drop' => ['images' => [[900, 'ada.png', 1, 'writer']]],
                ],
            ],
            'Nested morphTo disconnect clears both columns' => [
                'request' => [
                    'query' => 'mutation { updateImage(input: {id: 900, imageable: {disconnect: true}}) { id url imageable { __typename ... on Writer { id name } ... on Article { id title } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateImage' => ['id' => '900', 'url' => 'ada.png', 'imageable' => null]],
                    'add' => ['images' => [[900, 'ada.png', null, null]]],
                    'drop' => ['images' => [[900, 'ada.png', 1, 'writer']]],
                ],
            ],
            'Nested morphTo delete (PHP deletes the related row, Rust only clears the columns)' => [
                'request' => [
                    'query' => 'mutation { updateImage(input: {id: 900, imageable: {delete: true}}) { id url imageable { __typename ... on Writer { id name } ... on Article { id title } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateImage' => ['id' => '900', 'url' => 'ada.png', 'imageable' => null]],
                    'add' => ['images' => [[900, 'ada.png', null, null]]],
                    'drop' => ['writers' => [[1, 'Ada', 'Analyst']], 'images' => [[900, 'ada.png', 1, 'writer']]],
                ],
                'rust' => [
                    'data' => ['updateImage' => ['id' => '900', 'url' => 'ada.png', 'imageable' => null]],
                    'add' => ['images' => [[900, 'ada.png', null, null]]],
                    'drop' => ['images' => [[900, 'ada.png', 1, 'writer']]],
                ],
            ],
            '@nest runs nested relation operations (PHP ignores a belongsTo inside it, Rust connects it)' => [
                'request' => [
                    'query' => 'mutation { createNestedArticle(input: {title: "N", details: {writer: {connect: 3}, topics: {connect: [2]}}}) { id title summary status writer { id name } topics { id name pivot { weight } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'createNestedArticle' => [
                            'id' => '104',
                            'title' => 'N',
                            'summary' => null,
                            'status' => 'draft',
                            'writer' => null,
                            'topics' => [['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]]],
                        ],
                    ],
                    'add' => ['articles' => [[104, null, 'N', null, 'draft']], 'article_topic' => [[104, 2, null]]],
                ],
                'rust' => [
                    'data' => [
                        'createNestedArticle' => [
                            'id' => '104',
                            'title' => 'N',
                            'summary' => null,
                            'status' => 'draft',
                            'writer' => ['id' => '3', 'name' => 'Cleo'],
                            'topics' => [['id' => '2', 'name' => 'history', 'pivot' => ['weight' => null]]],
                        ],
                    ],
                    'add' => ['articles' => [[104, 3, 'N', null, 'draft']], 'article_topic' => [[104, 2, null]]],
                ],
            ],
            'A null @nest input runs nothing' => [
                'request' => [
                    'query' => 'mutation { createNestedArticle(input: {title: "N", details: null}) { id writer { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createNestedArticle' => ['id' => '104', 'writer' => null]],
                    'add' => ['articles' => [[104, null, 'N', null, 'draft']]],
                ],
            ],
        ];
    }
}
