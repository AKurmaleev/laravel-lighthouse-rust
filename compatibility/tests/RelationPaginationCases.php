<?php declare(strict_types=1);

namespace Compatibility;

final class RelationPaginationCases
{
    /**
     * @return array<string, array{
     *     request: array{query: string, variables: array},
     *     data: array<string, mixed>,
     *     error?: string,
     *     errorPath?: list<string|int>
     * }>
     */
    public static function all(): array
    {
        // Expected rows in query order for each parent, independent of either engine.
        $relations = [
            '@hasMany' => ['notes', 'comment', [
                11 => [['id' => '104'], ['id' => '101']],
                22 => [['id' => '103'], ['id' => '102']],
                44 => [],
            ]],
            '@morphMany' => ['notes', 'review', [
                11 => [['id' => '303'], ['id' => '301']],
                22 => [['id' => '302']],
                44 => [],
            ]],
            '@hasManyThrough' => ['notes', 'reply', [
                11 => [['id' => '203'], ['id' => '204'], ['id' => '201']],
                22 => [['id' => '202']],
                44 => [],
            ]],
            '@belongsToMany' => ['notes', 'bookmark', [
                11 => [
                    ['id' => '42', 'pivot' => ['caption' => 'follow-up']],
                    ['id' => '41', 'pivot' => ['caption' => 'source']],
                ],
                22 => [['id' => '42', 'pivot' => ['caption' => 'reference']]],
                44 => [],
            ]],
            '@morphToMany' => ['notes', 'link', [
                11 => [['id' => '42'], ['id' => '41']],
                22 => [['id' => '41']],
                44 => [],
            ]],
            '@morphedByMany' => ['links', 'note', [
                41 => [['id' => '22'], ['id' => '11']],
                42 => [['id' => '11']],
                43 => [],
            ]],
        ];

        $case = static fn (string $root, string $selection, array $parents): array => [
            'request' => ['query' => "{ $root { id page: $selection } }", 'variables' => []],
            'data' => [$root => $parents],
        ];
        // With first: 1 each page has at most one edge. The longest relation has three rows.
        $pages = [
            'first page' => [1, 'null', 'MQ=='],
            'second page' => [2, '"MQ=="', 'Mg=='],
            'past the end' => [4, '"Mw=="', null],
        ];

        $cases = [];
        foreach ($relations as $directive => [$root, $field, $parents]) {
            $fields = $directive === '@belongsToMany' ? 'id pivot { caption }' : 'id';
            foreach ($pages as $label => [$page, $after, $cursor]) {
                $paginator = $simple = $connection = [];
                foreach ($parents as $id => $rows) {
                    $row = $rows[$page - 1] ?? null;
                    $data = $row === null ? [] : [$row];
                    $total = count($rows);
                    $info = ['count' => count($data), 'currentPage' => $page, 'hasMorePages' => $total > $page];
                    $paginator[] = ['id' => (string) $id, 'page' => [
                        'data' => $data, 'paginatorInfo' => $info + ['total' => $total],
                    ]];
                    $simple[] = ['id' => (string) $id, 'page' => ['data' => $data, 'paginatorInfo' => $info]];
                    $connection[] = ['id' => (string) $id, 'page' => [
                        'edges' => $row === null ? [] : [['cursor' => $cursor, 'node' => $row]],
                        'pageInfo' => [
                            'total' => $total, 'hasNextPage' => $total > $page, 'hasPreviousPage' => $page > 1,
                            'startCursor' => $row === null ? null : $cursor,
                            'endCursor' => $row === null ? null : $cursor,
                        ],
                    ]];
                }

                $args = "first: 1, page: $page";
                $cases["$directive PAGINATOR $label"] = $case(
                    $root,
                    "{$field}Page($args) { data { $fields } paginatorInfo { count currentPage hasMorePages total } }",
                    $paginator,
                );
                $cases["$directive SIMPLE $label"] = $case(
                    $root,
                    "{$field}Simple($args) { data { $fields } paginatorInfo { count currentPage hasMorePages } }",
                    $simple,
                );
                $cases["$directive CONNECTION $label"] = $case(
                    $root,
                    "{$field}Connection(first: 1, after: $after) {
                        edges { cursor node { $fields } }
                        pageInfo { total hasNextPage hasPreviousPage startCursor endCursor }
                    }",
                    $connection,
                );
            }
        }

        $cases['@hasManyThrough counts replies across comments before paging'] = $case(
            'notes',
            'replyPage(first: 1, page: 3) { data { id } paginatorInfo { total hasMorePages } }',
            [
                ['id' => '11', 'page' => ['data' => [['id' => '201']], 'paginatorInfo' => ['total' => 3, 'hasMorePages' => false]]],
                ['id' => '22', 'page' => ['data' => [], 'paginatorInfo' => ['total' => 1, 'hasMorePages' => false]]],
                ['id' => '44', 'page' => ['data' => [], 'paginatorInfo' => ['total' => 0, 'hasMorePages' => false]]],
            ],
        );

        $cases['@hasManyThrough applies filters before the offset and total'] = $case(
            'notes',
            'replyPage(beforePosition: 4, first: 1, page: 2) { data { id } paginatorInfo { total } }',
            [
                ['id' => '11', 'page' => ['data' => [['id' => '201']], 'paginatorInfo' => ['total' => 2]]],
                ['id' => '22', 'page' => ['data' => [], 'paginatorInfo' => ['total' => 1]]],
                ['id' => '44', 'page' => ['data' => [], 'paginatorInfo' => ['total' => 0]]],
            ],
        );
        $cases['@hasManyThrough orders a full page across comments and detects the next row'] = $case(
            'notes',
            'replySimple(first: 2) { data { id } paginatorInfo { hasMorePages } }',
            [
                ['id' => '11', 'page' => [
                    'data' => [['id' => '203'], ['id' => '204']], 'paginatorInfo' => ['hasMorePages' => true],
                ]],
                ['id' => '22', 'page' => ['data' => [['id' => '202']], 'paginatorInfo' => ['hasMorePages' => false]]],
                ['id' => '44', 'page' => ['data' => [], 'paginatorInfo' => ['hasMorePages' => false]]],
            ],
        );

        $cases['@belongsToMany keeps captions and cursor ranges local to each parent'] = $case(
            'notes',
            'bookmarkConnection(first: 2) {
                edges { cursor node { id pivot { caption } } }
                pageInfo { startCursor endCursor hasNextPage }
            }',
            [
                ['id' => '11', 'page' => [
                    'edges' => [
                        ['cursor' => 'MQ==', 'node' => ['id' => '42', 'pivot' => ['caption' => 'follow-up']]],
                        ['cursor' => 'Mg==', 'node' => ['id' => '41', 'pivot' => ['caption' => 'source']]],
                    ],
                    'pageInfo' => ['startCursor' => 'MQ==', 'endCursor' => 'Mg==', 'hasNextPage' => false],
                ]],
                ['id' => '22', 'page' => [
                    'edges' => [
                        ['cursor' => 'MQ==', 'node' => ['id' => '42', 'pivot' => ['caption' => 'reference']]],
                    ],
                    'pageInfo' => ['startCursor' => 'MQ==', 'endCursor' => 'MQ==', 'hasNextPage' => false],
                ]],
                ['id' => '44', 'page' => [
                    'edges' => [],
                    'pageInfo' => ['startCursor' => null, 'endCursor' => null, 'hasNextPage' => false],
                ]],
            ],
        );

        $cases['@hasMany keeps aliased requests for different pages separate'] = [
            'request' => ['query' => <<<'GRAPHQL'
                { notes {
                    id
                    first: commentPage(first: 1, page: 1) { data { id } }
                    second: commentPage(first: 1, page: 2) { data { id } }
                } }
                GRAPHQL, 'variables' => []],
            'data' => ['notes' => [
                ['id' => '11', 'first' => ['data' => [['id' => '104']]], 'second' => ['data' => [['id' => '101']]]],
                ['id' => '22', 'first' => ['data' => [['id' => '103']]], 'second' => ['data' => [['id' => '102']]]],
                ['id' => '44', 'first' => ['data' => []], 'second' => ['data' => []]],
            ]],
        ];

        $zero = static fn (string $id, int $total): array => [
            'id' => $id,
            'reviewPage' => ['data' => [], 'paginatorInfo' => [
                'total' => $total, 'count' => 0, 'hasMorePages' => false, 'lastPage' => 0,
            ]],
            'reviewSimple' => ['data' => [], 'paginatorInfo' => ['count' => 0, 'currentPage' => 0, 'hasMorePages' => false]],
            // Batched relations use a length-aware paginator even in SIMPLE mode.
            'beforeZero' => ['paginatorInfo' => ['currentPage' => -2, 'hasMorePages' => true]],
            'reviewConnection' => ['edges' => [], 'pageInfo' => [
                'total' => $total, 'count' => 0, 'hasNextPage' => false, 'startCursor' => null, 'endCursor' => null,
                'lastPage' => 0,
            ]],
        ];
        $cases['@morphMany keeps totals but returns no rows for first zero'] = [
            'request' => ['query' => <<<'GRAPHQL'
                { notes {
                    id
                    reviewPage(first: 0) { data { id } paginatorInfo { total count hasMorePages lastPage } }
                    reviewSimple(first: 0, page: 0) { data { id } paginatorInfo { count currentPage hasMorePages } }
                    beforeZero: reviewSimple(first: 0, page: -2) { paginatorInfo { currentPage hasMorePages } }
                    reviewConnection(first: 0) {
                        edges { cursor node { id } }
                        pageInfo { total count hasNextPage startCursor endCursor lastPage }
                    }
                } }
                GRAPHQL, 'variables' => []],
            'data' => ['notes' => [$zero('11', 2), $zero('22', 1), $zero('44', 0)]],
        ];

        $shared = ['id' => '41', 'notePage' => ['data' => [['id' => '11']], 'paginatorInfo' => ['total' => 2]]];
        $single = ['id' => '42', 'notePage' => ['data' => [], 'paginatorInfo' => ['total' => 1]]];
        $cases['@morphToMany paginates the inverse @morphedByMany relation on a shared link'] = $case(
            'notes',
            'linkSimple(first: 2) {
                data { id notePage(first: 1, page: 2) { data { id } paginatorInfo { total } } }
            }',
            [
                ['id' => '11', 'page' => ['data' => [$single, $shared]]],
                ['id' => '22', 'page' => ['data' => [$shared]]],
                ['id' => '44', 'page' => ['data' => []]],
            ],
        );

        $cases['@morphMany rejects a negative page size for one nullable parent'] = [
            'request' => ['query' => <<<'GRAPHQL'
                { firstNote(pattern: "Active note eleven") {
                    reviewPage(first: -1) { data { id } }
                } }
                GRAPHQL, 'variables' => []],
            'data' => ['firstNote' => null],
            'error' => 'Requested pagination amount must be non-negative, got -1.',
            'errorPath' => ['firstNote', 'reviewPage'],
        ];
        $cases['@morphMany does not validate a negative page size without parents'] = [
            'request' => ['query' => <<<'GRAPHQL'
                { notes(afterId: 100) {
                    id
                    reviewPage(first: -1) { data { id } }
                } }
                GRAPHQL, 'variables' => []],
            'data' => ['notes' => []],
        ];

        return $cases;
    }
}
