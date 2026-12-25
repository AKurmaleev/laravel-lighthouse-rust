<?php declare(strict_types=1);

namespace Compatibility;

final class RelationPaginationCases
{
    /**
     * @return array<string, array{
     *     request: array{query: string, variables: array},
     *     data: array<string, mixed>
     * }>
     */
    public static function all(): array
    {
        $case = static fn (string $selection, array $parents, string $root = 'notes'): array => [
            'request' => [
                'query' => "{ $root { id page: $selection } }",
                'variables' => [],
            ],
            'data' => [$root => $parents],
        ];
        $paginator = static fn (string $parent, ?array $row, int $total): array => [
            'id' => $parent,
            'page' => [
                'data' => $row === null ? [] : [$row],
                'paginatorInfo' => ['total' => $total],
            ],
        ];
        $simple = static fn (string $parent, ?string $id, bool $more): array => [
            'id' => $parent,
            'page' => [
                'data' => $id === null ? [] : [['id' => $id]],
                'paginatorInfo' => ['hasMorePages' => $more],
            ],
        ];

        return [
            '@hasMany keeps the second page within each note' => $case(
                'commentPage(first: 1, page: 2) { data { id } paginatorInfo { total } }',
                [$paginator('11', ['id' => '101'], 2), $paginator('22', ['id' => '102'], 2), $paginator('44', null, 0)],
            ),
            '@morphMany excludes reviews of a different type with the same ID' => $case(
                'reviews(first: 1) { data { id } paginatorInfo { hasMorePages } }',
                [$simple('11', '303', true), $simple('22', '302', false), $simple('44', null, false)],
            ),
            '@hasManyThrough counts replies across comments before paging' => $case(
                'replies(first: 1, page: 3) { data { id } paginatorInfo { total } }',
                [$paginator('11', ['id' => '201'], 3), $paginator('22', null, 1), $paginator('44', null, 0)],
            ),
            '@belongsToMany keeps separate captions for a link shared by two notes' => $case(
                'bookmarks(first: 1) { data { id pivot { caption } } paginatorInfo { total } }',
                [
                    $paginator('11', ['id' => '42', 'pivot' => ['caption' => 'follow-up']], 2),
                    $paginator('22', ['id' => '42', 'pivot' => ['caption' => 'reference']], 1),
                    $paginator('44', null, 0),
                ],
            ),
            '@morphToMany continues each connection after the first cursor' => $case(
                'links(first: 1, after: "MQ==") { edges { cursor node { id } } pageInfo { total } }',
                [
                    ['id' => '11', 'page' => [
                        'edges' => [['cursor' => 'Mg==', 'node' => ['id' => '41']]],
                        'pageInfo' => ['total' => 2],
                    ]],
                    ['id' => '22', 'page' => ['edges' => [], 'pageInfo' => ['total' => 1]]],
                    ['id' => '44', 'page' => ['edges' => [], 'pageInfo' => ['total' => 0]]],
                ],
            ),
            '@morphedByMany excludes soft-deleted notes and other model types' => $case(
                'notes(first: 1) { data { id } paginatorInfo { hasMorePages } }',
                [$simple('41', '11', false), $simple('42', '22', true), $simple('43', null, false)],
                'links',
            ),
        ];
    }
}
