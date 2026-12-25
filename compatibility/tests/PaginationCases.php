<?php declare(strict_types=1);

namespace Compatibility;

final class PaginationCases
{
    /**
     * @return array<string, array{
     *     request: array{query: string, variables: array},
     *     data: array<string, mixed>
     * }>
     */
    public static function all(): array
    {
        $paginator = <<<'GRAPHQL'
            query ($page: Int!, $pattern: String, $first: Int! = 2) {
                page: notePages(first: $first, page: $page, pattern: $pattern) {
                    data { id }
                    paginatorInfo { count currentPage firstItem lastItem perPage hasMorePages lastPage total }
                }
            }
            GRAPHQL;
        $simple = <<<'GRAPHQL'
            query ($page: Int!, $pattern: String) {
                page: simpleNotes(first: 2, page: $page, pattern: $pattern) {
                    data { id }
                    paginatorInfo { count currentPage firstItem lastItem perPage hasMorePages }
                }
            }
            GRAPHQL;
        $connection = <<<'GRAPHQL'
            query ($after: String, $pattern: String, $first: Int! = 2) {
                page: relayNotes(first: $first, after: $after, pattern: $pattern) {
                    edges { cursor node { id } }
                    pageInfo { hasNextPage hasPreviousPage startCursor endCursor total count currentPage lastPage }
                }
            }
            GRAPHQL;

        $case = static fn (string $query, array $variables, array $page): array => [
            'request' => ['query' => $query, 'variables' => $variables],
            'data' => ['page' => $page],
        ];

        $one = ['pattern' => 'Active note twenty-two'];
        $deleted = ['pattern' => 'Deleted%'];
        $firstInfo = [
            'count' => 2, 'currentPage' => 1, 'firstItem' => 1, 'lastItem' => 2, 'perPage' => 2, 'hasMorePages' => true,
        ];
        $secondInfo = [
            'count' => 1, 'currentPage' => 2, 'firstItem' => 3, 'lastItem' => 3, 'perPage' => 2, 'hasMorePages' => false,
        ];
        $filteredInfo = [
            'count' => 1, 'currentPage' => 1, 'firstItem' => 1, 'lastItem' => 1, 'perPage' => 2, 'hasMorePages' => false,
        ];
        $emptyInfo = [
            'count' => 0, 'currentPage' => 1, 'firstItem' => null, 'lastItem' => null, 'perPage' => 2, 'hasMorePages' => false,
        ];
        $zeroInfo = array_replace($emptyInfo, ['perPage' => 0]) + ['lastPage' => 0];

        return [
            '@paginate returns the first page and total' => $case($paginator, ['page' => 1], [
                'data' => [['id' => '44'], ['id' => '22']],
                'paginatorInfo' => $firstInfo + ['lastPage' => 2, 'total' => 3],
            ]),
            '@paginate returns the last page' => $case($paginator, ['page' => 2], [
                'data' => [['id' => '11']],
                'paginatorInfo' => $secondInfo + ['lastPage' => 2, 'total' => 3],
            ]),
            '@paginate filters both rows and total' => $case($paginator, ['page' => 1] + $one, [
                'data' => [['id' => '22']],
                'paginatorInfo' => $filteredInfo + ['lastPage' => 1, 'total' => 1],
            ]),
            '@paginate excludes deleted notes from the total' => $case($paginator, ['page' => 1] + $deleted, [
                'data' => [],
                'paginatorInfo' => $emptyInfo + ['lastPage' => 1, 'total' => 0],
            ]),
            '@paginate keeps the total with first zero' => $case($paginator, ['first' => 0, 'page' => 1], [
                'data' => [],
                'paginatorInfo' => $zeroInfo + ['total' => 3],
            ]),
            '@paginate has zero pages with first zero and no matches' => $case($paginator, ['first' => 0, 'page' => 1] + $deleted, [
                'data' => [],
                'paginatorInfo' => $zeroInfo + ['total' => 0],
            ]),
            '@paginate keeps a negative page with first zero' => $case($paginator, ['first' => 0, 'page' => -2], [
                'data' => [],
                'paginatorInfo' => array_replace($zeroInfo, ['currentPage' => -2, 'hasMorePages' => true]) + ['total' => 3],
            ]),
            '@paginate normalizes a negative page with a positive page size' => $case($paginator, ['page' => -2], [
                'data' => [['id' => '44'], ['id' => '22']],
                'paginatorInfo' => $firstInfo + ['lastPage' => 2, 'total' => 3],
            ]),

            'SIMPLE returns the first page' => $case($simple, ['page' => 1], [
                'data' => [['id' => '44'], ['id' => '22']],
                'paginatorInfo' => $firstInfo,
            ]),
            'SIMPLE returns the last page' => $case($simple, ['page' => 2], [
                'data' => [['id' => '11']],
                'paginatorInfo' => $secondInfo,
            ]),
            'SIMPLE filters the page' => $case($simple, ['page' => 1] + $one, [
                'data' => [['id' => '22']],
                'paginatorInfo' => $filteredInfo,
            ]),
            'SIMPLE returns an empty page for deleted notes' => $case($simple, ['page' => 1] + $deleted, [
                'data' => [],
                'paginatorInfo' => $emptyInfo,
            ]),
            // Lighthouse 6.79 leaves hasMorePages unset on the root ZeroPerPagePaginator.
            'SIMPLE keeps page zero with first zero' => $case(
                '{ page: simpleNotes(first: 0, page: 0) { data { id } paginatorInfo { count currentPage perPage } } }',
                [],
                ['data' => [], 'paginatorInfo' => ['count' => 0, 'currentPage' => 0, 'perPage' => 0]],
            ),

            'CONNECTION returns edges and cursors for the first page' => $case($connection, [], [
                'edges' => [
                    ['cursor' => 'MQ==', 'node' => ['id' => '44']],
                    ['cursor' => 'Mg==', 'node' => ['id' => '22']],
                ],
                'pageInfo' => [
                    'hasNextPage' => true, 'hasPreviousPage' => false, 'startCursor' => 'MQ==', 'endCursor' => 'Mg==',
                    'total' => 3, 'count' => 2, 'currentPage' => 1, 'lastPage' => 2,
                ],
            ]),
            'CONNECTION continues after the second cursor' => $case($connection, ['after' => 'Mg=='], [
                'edges' => [['cursor' => 'Mw==', 'node' => ['id' => '11']]],
                'pageInfo' => [
                    'hasNextPage' => false, 'hasPreviousPage' => true, 'startCursor' => 'Mw==', 'endCursor' => 'Mw==',
                    'total' => 3, 'count' => 1, 'currentPage' => 2, 'lastPage' => 2,
                ],
            ]),
            'CONNECTION numbers the filtered edge from the start' => $case($connection, $one, [
                'edges' => [['cursor' => 'MQ==', 'node' => ['id' => '22']]],
                'pageInfo' => [
                    'hasNextPage' => false, 'hasPreviousPage' => false, 'startCursor' => 'MQ==', 'endCursor' => 'MQ==',
                    'total' => 1, 'count' => 1, 'currentPage' => 1, 'lastPage' => 1,
                ],
            ]),
            'CONNECTION returns null cursors when only deleted notes match' => $case($connection, $deleted, [
                'edges' => [],
                'pageInfo' => [
                    'hasNextPage' => false, 'hasPreviousPage' => false, 'startCursor' => null, 'endCursor' => null,
                    'total' => 0, 'count' => 0, 'currentPage' => 1, 'lastPage' => 1,
                ],
            ]),
            'CONNECTION keeps the total and resets cursors with first zero' => $case($connection, ['first' => 0, 'after' => 'Mg=='], [
                'edges' => [],
                'pageInfo' => [
                    'hasNextPage' => false, 'hasPreviousPage' => false, 'startCursor' => null, 'endCursor' => null,
                    'total' => 3, 'count' => 0, 'currentPage' => 1, 'lastPage' => 0,
                ],
            ]),
        ];
    }
}
