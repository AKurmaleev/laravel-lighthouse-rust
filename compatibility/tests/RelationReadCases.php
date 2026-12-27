<?php declare(strict_types=1);

namespace Compatibility;

final class RelationReadCases
{
    /**
     * Single-model relations, eager loading and counts.
     *
     * @return array<string, array{request: array{query: string, variables: array, user?: int}, expected: array, rust?: array}>
     */
    public static function all(): array
    {
        return [
            '@hasOne, @hasOneThrough, @morphOne, @with and @withCount with and without related rows' => [
                'request' => [
                    'query' => '{ writers { id name profile { id motto } badge { id label } avatar { id url } articlesCount loadedArticles { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'writers' => [
                            [
                                'id' => '1',
                                'name' => 'Ada',
                                'profile' => ['id' => '10', 'motto' => 'Count on it'],
                                'badge' => ['id' => '500', 'label' => 'gold'],
                                'avatar' => ['id' => '900', 'url' => 'ada.png'],
                                'articlesCount' => 2,
                                'loadedArticles' => [['id' => '100'], ['id' => '101']],
                            ],
                            [
                                'id' => '2',
                                'name' => 'Brian',
                                'profile' => ['id' => '20', 'motto' => null],
                                'badge' => null,
                                'avatar' => null,
                                'articlesCount' => 1,
                                'loadedArticles' => [['id' => '102']],
                            ],
                            [
                                'id' => '3',
                                'name' => 'Cleo',
                                'profile' => null,
                                'badge' => null,
                                'avatar' => null,
                                'articlesCount' => 0,
                                'loadedArticles' => [],
                            ],
                        ],
                    ],
                ],
            ],
            '@belongsTo from a hasOne row' => [
                'request' => [
                    'query' => '{ profiles { id writer { id name } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'profiles' => [
                            ['id' => '10', 'writer' => ['id' => '1', 'name' => 'Ada']],
                            ['id' => '20', 'writer' => ['id' => '2', 'name' => 'Brian']],
                        ],
                    ],
                ],
            ],
            '@belongsTo with a null key, @withCount on a pivot and morphMany rows' => [
                'request' => [
                    'query' => '{ articles { id writer { id name } topicsCount images { id url } owner { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'articles' => [
                            [
                                'id' => '100',
                                'writer' => ['id' => '1', 'name' => 'Ada'],
                                'topicsCount' => 2,
                                'images' => [['id' => '901', 'url' => 'engines.png']],
                                'owner' => ['id' => '1'],
                            ],
                            [
                                'id' => '101',
                                'writer' => ['id' => '1', 'name' => 'Ada'],
                                'topicsCount' => 0,
                                'images' => [],
                                'owner' => ['id' => '1'],
                            ],
                            [
                                'id' => '102',
                                'writer' => ['id' => '2', 'name' => 'Brian'],
                                'topicsCount' => 1,
                                'images' => [],
                                'owner' => ['id' => '2'],
                            ],
                            [
                                'id' => '103',
                                'writer' => null,
                                'topicsCount' => 0,
                                'images' => [],
                                'owner' => null,
                            ],
                        ],
                    ],
                ],
            ],
            '@morphTo returns each member type and null' => [
                'request' => [
                    'query' => '{ images { id imageable { __typename ... on Writer { id name } ... on Article { id title } } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'images' => [
                            [
                                'id' => '900',
                                'imageable' => ['__typename' => 'Writer', 'id' => '1', 'name' => 'Ada'],
                            ],
                            [
                                'id' => '901',
                                'imageable' => ['__typename' => 'Article', 'id' => '100', 'title' => 'Engines'],
                            ],
                            ['id' => '902', 'imageable' => null],
                        ],
                    ],
                ],
            ],
            'Two aliases of a @withCount field' => [
                'request' => [
                    'query' => '{ writers { id a: articlesCount b: articlesCount articles { id } } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => [
                        'writers' => [
                            [
                                'id' => '1',
                                'a' => 2,
                                'b' => 2,
                                'articles' => [['id' => '100'], ['id' => '101']],
                            ],
                            ['id' => '2', 'a' => 1, 'b' => 1, 'articles' => [['id' => '102']]],
                            ['id' => '3', 'a' => 0, 'b' => 0, 'articles' => []],
                        ],
                    ],
                ],
            ],
        ];
    }
}
