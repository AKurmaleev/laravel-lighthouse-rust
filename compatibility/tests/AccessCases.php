<?php declare(strict_types=1);

namespace Compatibility;

final class AccessCases
{
    /**
     * Authentication and authorization directives. Users 1 and 2 are seeded.
     *
     * @return array<string, array{request: array{query: string, variables: array, user?: int}, expected: array, rust?: array}>
     */
    public static function all(): array
    {
        return [
            '@auth returns null to a guest' => [
                'request' => [
                    'query' => '{ me { id name } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['me' => null]],
            ],
            '@auth returns the signed-in user' => [
                'request' => [
                    'query' => '{ me { id name } }',
                    'variables' => [],
                    'user' => 2,
                ],
                'expected' => ['data' => ['me' => ['id' => '2', 'name' => 'Brian']]],
            ],
            '@guard rejects a guest' => [
                'request' => [
                    'query' => '{ guardedArticles { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'Unauthenticated.', 'path' => ['guardedArticles']]],
                ],
            ],
            '@guard admits a signed-in user' => [
                'request' => [
                    'query' => '{ guardedArticles { id } }',
                    'variables' => [],
                    'user' => 2,
                ],
                'expected' => [
                    'data' => [
                        'guardedArticles' => [['id' => '100'], ['id' => '101'], ['id' => '102'], ['id' => '103']],
                    ],
                ],
            ],
            '@can admits the user allowed by a gate' => [
                'request' => [
                    'query' => '{ adminArticleCount }',
                    'variables' => [],
                    'user' => 1,
                ],
                'expected' => ['data' => ['adminArticleCount' => 4]],
            ],
            '@can rejects another user' => [
                'request' => [
                    'query' => '{ adminArticleCount }',
                    'variables' => [],
                    'user' => 2,
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'This action is unauthorized.', 'path' => ['adminArticleCount']]],
                ],
            ],
            '@can rejects a guest' => [
                'request' => [
                    'query' => '{ adminArticleCount }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'This action is unauthorized.', 'path' => ['adminArticleCount']]],
                ],
            ],
            '@canModel admits the user allowed by a policy' => [
                'request' => [
                    'query' => '{ creatableArticleCount }',
                    'variables' => [],
                    'user' => 1,
                ],
                'expected' => ['data' => ['creatableArticleCount' => 4]],
            ],
            '@canModel rejects another user' => [
                'request' => [
                    'query' => '{ creatableArticleCount }',
                    'variables' => [],
                    'user' => 2,
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'This action is unauthorized.', 'path' => ['creatableArticleCount']]],
                ],
            ],
            '@canFind admits a guest to a published article' => [
                'request' => [
                    'query' => '{ viewArticle(id: 100) { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['viewArticle' => ['id' => '100']]],
            ],
            '@canFind admits the author of a draft' => [
                'request' => [
                    'query' => '{ viewArticle(id: 101) { id } }',
                    'variables' => [],
                    'user' => 1,
                ],
                'expected' => ['data' => ['viewArticle' => ['id' => '101']]],
            ],
            '@canFind rejects another user\'s draft' => [
                'request' => [
                    'query' => '{ viewArticle(id: 101) { id } }',
                    'variables' => [],
                    'user' => 2,
                ],
                'expected' => [
                    'data' => ['viewArticle' => null],
                    'errors' => [['message' => 'This action is unauthorized.', 'path' => ['viewArticle']]],
                ],
            ],
            '@canFind with an unknown ID (the model name in the message differs)' => [
                'request' => [
                    'query' => '{ viewArticle(id: 999) { id } }',
                    'variables' => [],
                    'user' => 1,
                ],
                'expected' => [
                    'data' => ['viewArticle' => null],
                    'errors' => [
                        [
                            'message' => 'No query results for model [Compatibility\\Article] 999',
                            'path' => ['viewArticle'],
                        ],
                    ],
                ],
                'rust' => [
                    'data' => ['viewArticle' => null],
                    'errors' => [['message' => 'No query results for model [Article] 999', 'path' => ['viewArticle']]],
                ],
            ],
            '@canResolved admits the author' => [
                'request' => [
                    'query' => '{ resolvedArticle(id: 101) { id } }',
                    'variables' => [],
                    'user' => 1,
                ],
                'expected' => ['data' => ['resolvedArticle' => ['id' => '101']]],
            ],
            '@canResolved rejects another user' => [
                'request' => [
                    'query' => '{ resolvedArticle(id: 101) { id } }',
                    'variables' => [],
                    'user' => 2,
                ],
                'expected' => [
                    'data' => ['resolvedArticle' => null],
                    'errors' => [['message' => 'This action is unauthorized.', 'path' => ['resolvedArticle']]],
                ],
            ],
            '@canResolved when nothing is found (PHP rejects, Rust returns null)' => [
                'request' => [
                    'query' => '{ resolvedArticle(id: 999) { id } }',
                    'variables' => [],
                    'user' => 1,
                ],
                'expected' => [
                    'data' => ['resolvedArticle' => null],
                    'errors' => [['message' => 'This action is unauthorized.', 'path' => ['resolvedArticle']]],
                ],
                'rust' => ['data' => ['resolvedArticle' => null]],
            ],
            '@canQuery rejects when one matched article is not viewable' => [
                'request' => [
                    'query' => '{ viewableArticles { id } }',
                    'variables' => [],
                    'user' => 1,
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [['message' => 'This action is unauthorized.', 'path' => ['viewableArticles']]],
                ],
            ],
            '@canQuery admits a filter that matches only viewable articles' => [
                'request' => [
                    'query' => '{ viewableArticles(status: "published") { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['viewableArticles' => [['id' => '100']]]],
            ],
            '@whereAuth returns the user\'s articles' => [
                'request' => [
                    'query' => '{ myArticles { id } }',
                    'variables' => [],
                    'user' => 1,
                ],
                'expected' => ['data' => ['myArticles' => [['id' => '100'], ['id' => '101']]]],
            ],
            '@whereAuth follows the signed-in user' => [
                'request' => [
                    'query' => '{ myArticles { id } }',
                    'variables' => [],
                    'user' => 2,
                ],
                'expected' => ['data' => ['myArticles' => [['id' => '102']]]],
            ],
            '@whereAuth returns nothing to a guest' => [
                'request' => [
                    'query' => '{ myArticles { id } }',
                    'variables' => [],
                ],
                'expected' => ['data' => ['myArticles' => []]],
            ],
            '@canFind lets the author update' => [
                'request' => [
                    'query' => 'mutation { updateOwnArticle(id: 100, title: "Own") { id title } }',
                    'variables' => [],
                    'user' => 1,
                ],
                'expected' => [
                    'data' => ['updateOwnArticle' => ['id' => '100', 'title' => 'Own']],
                    'add' => ['articles' => [[100, 1, 'Own', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            '@canFind stops another user\'s update without writing' => [
                'request' => [
                    'query' => 'mutation { updateOwnArticle(id: 100, title: "Theirs") { id title } }',
                    'variables' => [],
                    'user' => 2,
                ],
                'expected' => [
                    'data' => ['updateOwnArticle' => null],
                    'errors' => [['message' => 'This action is unauthorized.', 'path' => ['updateOwnArticle']]],
                ],
            ],
            '@canFind stops a guest\'s update without writing' => [
                'request' => [
                    'query' => 'mutation { updateOwnArticle(id: 100, title: "Theirs") { id title } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['updateOwnArticle' => null],
                    'errors' => [['message' => 'This action is unauthorized.', 'path' => ['updateOwnArticle']]],
                ],
            ],
            '@can with find lets the author update' => [
                'request' => [
                    'query' => 'mutation { renameArticleAsOwner(id: 100, title: "Own") { id title } }',
                    'variables' => [],
                    'user' => 1,
                ],
                'expected' => [
                    'data' => ['renameArticleAsOwner' => ['id' => '100', 'title' => 'Own']],
                    'add' => ['articles' => [[100, 1, 'Own', 'Gears', 'published']]],
                    'drop' => ['articles' => [[100, 1, 'Engines', 'Gears', 'published']]],
                ],
            ],
            '@can with find stops another user\'s update without writing' => [
                'request' => [
                    'query' => 'mutation { renameArticleAsOwner(id: 100, title: "Theirs") { id title } }',
                    'variables' => [],
                    'user' => 2,
                ],
                'expected' => [
                    'data' => ['renameArticleAsOwner' => null],
                    'errors' => [['message' => 'This action is unauthorized.', 'path' => ['renameArticleAsOwner']]],
                ],
            ],
        ];
    }
}
