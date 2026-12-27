<?php declare(strict_types=1);

namespace Compatibility;

final class InputCases
{
    /**
     * Directives that change or check input values.
     *
     * @return array<string, array{request: array{query: string, variables: array, user?: int}, expected: array, rust?: array}>
     */
    public static function all(): array
    {
        return [
            '@trim removes surrounding whitespace from an argument' => [
                'request' => [
                    'query' => 'mutation { createTrimmedTopic(name: "  padded  ") { id name } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createTrimmedTopic' => ['id' => '4', 'name' => 'padded']],
                    'add' => ['topics' => [[4, 'padded']]],
                ],
            ],
            '@trim of a blank required string stores an empty string' => [
                'request' => [
                    'query' => 'mutation { createTrimmedTopic(name: "   ") { id name } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createTrimmedTopic' => ['id' => '4', 'name' => '']],
                    'add' => ['topics' => [[4, '']]],
                ],
            ],
            '@trim on a filter argument' => [
                'request' => [
                    'query' => '{ articlesTitled(title: "  Engines ") { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['articlesTitled' => [['id' => '100']]]],
            ],
            '@trim of a blank nullable filter argument' => [
                'request' => [
                    'query' => '{ articlesTitled(title: "  ") { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['articlesTitled' => []]],
            ],
            '@trim on a field trims every argument' => [
                'request' => [
                    'query' => 'mutation { createWriterTrimmingAll(name: "  Dee ", bio: " x ") { id name bio } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createWriterTrimmingAll' => ['id' => '4', 'name' => 'Dee', 'bio' => 'x']],
                    'add' => ['writers' => [[4, 'Dee', 'x']]],
                ],
            ],
            'Global trimming reaches nested inputs and blanks become null' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "  T ", summary: "", topics: {create: [{name: "  n  "}]}}) { title summary topics { name } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticle' => ['title' => 'T', 'summary' => null, 'topics' => [['name' => 'n']]]],
                    'add' => [
                        'articles' => [[104, null, 'T', null, 'draft']],
                        'topics' => [[4, 'n']],
                        'article_topic' => [[104, 4, null]],
                    ],
                ],
            ],
            '@convertEmptyStringsToNull on a field converts a nullable argument' => [
                'request' => [
                    'query' => 'mutation { createWriterNullingEmpty(name: "Dee", bio: "") { id name bio } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createWriterNullingEmpty' => ['id' => '4', 'name' => 'Dee', 'bio' => null]],
                    'add' => ['writers' => [[4, 'Dee', null]]],
                ],
            ],
            'A blank nullable string is trimmed and then stored as null' => [
                'request' => [
                    'query' => 'mutation { createWriterNullingEmpty(name: "Dee", bio: "  ") { id name bio } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createWriterNullingEmpty' => ['id' => '4', 'name' => 'Dee', 'bio' => null]],
                    'add' => ['writers' => [[4, 'Dee', null]]],
                ],
            ],
            '@convertEmptyStringsToNull on a field keeps an empty required string' => [
                'request' => [
                    'query' => 'mutation { createWriterNullingEmpty(name: "") { id name bio } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createWriterNullingEmpty' => ['id' => '4', 'name' => '', 'bio' => null]],
                    'add' => ['writers' => [[4, '', null]]],
                ],
            ],
            'An empty string in a nested input becomes null only for a nullable field' => [
                'request' => [
                    'query' => 'mutation { createArticle(input: {title: "", writer: {create: {name: "", bio: ""}}}) { title writer { name bio } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticle' => ['title' => '', 'writer' => ['name' => '', 'bio' => null]]],
                    'add' => ['articles' => [[104, 4, '', null, 'draft']], 'writers' => [[4, '', null]]],
                ],
            ],
            'An empty nullable string in a @createMany item stays empty' => [
                'request' => [
                    'query' => 'mutation { createArticles(inputs: [{title: "T", summary: ""}]) { summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createArticles' => [['summary' => '']]],
                    'add' => ['articles' => [[104, null, 'T', '', 'draft']]],
                ],
            ],
            'An empty nullable string in a nested create list stays empty' => [
                'request' => [
                    'query' => 'mutation { createWriter(input: {name: "Dee", articles: {create: [{title: "T", summary: " "}]}}) { articles { summary } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createWriter' => ['articles' => [['summary' => '']]]],
                    'add' => ['writers' => [[4, 'Dee', null]], 'articles' => [[104, 4, 'T', '', 'draft']]],
                ],
            ],
            'An empty item of a list of required strings stays empty' => [
                'request' => [
                    'query' => '{ notes(labels: ["", "blue"]) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['notes' => [['id' => '22']]],
                ],
            ],
            '@convertEmptyStringsToNull on a required argument converts it' => [
                'request' => [
                    'query' => 'mutation { createConvertedProfile(motto: "") { motto } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createConvertedProfile' => ['motto' => null]],
                    'add' => ['profiles' => [[21, null, null]]],
                ],
            ],
            '@convertEmptyStringsToNull on an input field reaches list items' => [
                'request' => [
                    'query' => 'mutation { createConvertedArticles(inputs: [{title: "T", summary: ""}, {title: "", summary: "s"}]) { title summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createConvertedArticles' => [['title' => 'T', 'summary' => null], ['title' => '', 'summary' => 's']]],
                    'add' => ['articles' => [[104, null, 'T', null, 'draft'], [105, null, '', 's', 'draft']]],
                ],
            ],
            'An empty value in a where condition is compared as given' => [
                'request' => [
                    'query' => '{ filteredNotes(where: {column: "label", operator: EQ, value: ""}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['filteredNotes' => []],
                ],
            ],
            'An empty column in a where condition adds no condition' => [
                'request' => [
                    'query' => '{ filteredNotes(where: {AND: [{column: "", value: 1}, {column: "label", value: "blue"}]}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['filteredNotes' => [['id' => '22']]],
                ],
            ],
            '@convertEmptyStringsToNull turns an empty filter into a null comparison' => [
                'request' => [
                    'query' => '{ articlesSummarized(summary: "") { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['articlesSummarized' => [['id' => '101'], ['id' => '103']]]],
            ],
            '@convertEmptyStringsToNull keeps a filled filter' => [
                'request' => [
                    'query' => '{ articlesSummarized(summary: "Gears") { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['articlesSummarized' => [['id' => '100']]]],
            ],
            '@drop keeps an input field away from the model' => [
                'request' => [
                    'query' => 'mutation { createDroppedArticle(input: {title: "D", ignored: "zz", summary: "s"}) { id title summary } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createDroppedArticle' => ['id' => '104', 'title' => 'D', 'summary' => 's']],
                    'add' => ['articles' => [[104, null, 'D', 's', 'draft']]],
                ],
            ],
            '@inject passes the signed-in user ID to the mutation' => [
                'request' => [
                    'query' => 'mutation { createMyArticle(title: "Mine") { id writer { id } } }',
                    'variables' => [],
                    'user' => 2,
                ],
                'expected' => [
                    'data' => ['createMyArticle' => ['id' => '104', 'writer' => ['id' => '2']]],
                    'add' => ['articles' => [[104, 2, 'Mine', null, 'draft']]],
                ],
            ],
            '@guard rejects a guest before an injected write' => [
                'request' => [
                    'query' => 'mutation { createMyArticle(title: "Mine") { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Unauthenticated.', 'path' => ['createMyArticle']]],
                ],
            ],
            '@rules accepts valid input' => [
                'request' => [
                    'query' => 'mutation { createRuledArticle(input: {title: "Valid", summary: "ok", status: "draft"}) { id title } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createRuledArticle' => ['id' => '104', 'title' => 'Valid']],
                    'add' => ['articles' => [[104, null, 'Valid', 'ok', 'draft']]],
                ],
            ],
            '@rules reports every failing input field' => [
                'request' => [
                    'query' => 'mutation { createRuledArticle(input: {title: "No", summary: "too long", status: "bad"}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [
                        [
                            'message' => 'Validation failed for the field [createRuledArticle].',
                            'path' => ['createRuledArticle'],
                            'validation' => [
                                'input.title' => ['The input.title field must be at least 3 characters.'],
                                'input.summary' => ['The input.summary field must not be greater than 5 characters.'],
                                'input.status' => ['The selected input.status is invalid.'],
                            ],
                        ],
                    ],
                ],
            ],
            '@rules required rejects an omitted field' => [
                'request' => [
                    'query' => 'mutation { createRuledArticle(input: {title: "Valid"}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [
                        [
                            'message' => 'Validation failed for the field [createRuledArticle].',
                            'path' => ['createRuledArticle'],
                            'validation' => ['input.status' => ['The input.status field is required.']],
                        ],
                    ],
                ],
            ],
            '@rules required rejects explicit null' => [
                'request' => [
                    'query' => 'mutation { createRuledArticle(input: {title: "Valid", status: null}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [
                        [
                            'message' => 'Validation failed for the field [createRuledArticle].',
                            'path' => ['createRuledArticle'],
                            'validation' => ['input.status' => ['The input.status field is required.']],
                        ],
                    ],
                ],
            ],
            '@rules min accepts an empty required string' => [
                'request' => [
                    'query' => 'mutation { createRuledArticle(input: {title: "", status: "draft"}) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createRuledArticle' => ['id' => '104']],
                    'add' => ['articles' => [[104, null, '', null, 'draft']]],
                ],
            ],
            '@rules on a later @createMany input rejects the whole list' => [
                'request' => [
                    'query' => 'mutation { createRuledTopics(inputs: [{name: "good"}, {name: "no"}]) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [
                        [
                            'message' => 'Validation failed for the field [createRuledTopics].',
                            'path' => ['createRuledTopics'],
                            'validation' => ['inputs.1.name' => ['The inputs.1.name field must be at least 3 characters.']],
                        ],
                    ],
                ],
            ],
            '@rules failing on a second alias keeps the first write' => [
                'request' => [
                    'query' => 'mutation { a: createRuledTopics(inputs: [{name: "first"}]) { id } b: createRuledTopics(inputs: [{name: "no"}]) { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [
                        [
                            'message' => 'Validation failed for the field [b].',
                            'path' => ['b'],
                            'validation' => ['inputs.0.name' => ['The inputs.0.name field must be at least 3 characters.']],
                        ],
                    ],
                    'add' => ['topics' => [[4, 'first']]],
                ],
            ],
            '@rulesForArray accepts a list of the minimum size' => [
                'request' => [
                    'query' => 'mutation { createListedTopics(inputs: [{name: "a"}, {name: "b"}]) { id name } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createListedTopics' => [['id' => '4', 'name' => 'a'], ['id' => '5', 'name' => 'b']]],
                    'add' => ['topics' => [[4, 'a'], [5, 'b']]],
                ],
            ],
            '@rulesForArray rejects a short list' => [
                'request' => [
                    'query' => 'mutation { createListedTopics(inputs: [{name: "a"}]) { id name } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [
                        [
                            'message' => 'Validation failed for the field [createListedTopics].',
                            'path' => ['createListedTopics'],
                            'validation' => ['inputs' => ['The inputs field must have at least 2 items.']],
                        ],
                    ],
                ],
            ],
            '@rules on a query argument rejects the value' => [
                'request' => [
                    'query' => '{ ruledArticles(title: "no") { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['ruledArticles' => null],
                    'errors' => [
                        [
                            'message' => 'Validation failed for the field [ruledArticles].',
                            'path' => ['ruledArticles'],
                            'validation' => ['title' => ['The title field must be at least 3 characters.']],
                        ],
                    ],
                ],
            ],
            '@rules on a query argument accepts the value' => [
                'request' => [
                    'query' => '{ ruledArticles(title: "Engines") { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['ruledArticles' => [['id' => '100']]]],
            ],
        ];
    }
}
