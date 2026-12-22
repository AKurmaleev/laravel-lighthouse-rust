<?php declare(strict_types=1);

namespace Compatibility;

final class MutationCases
{
    /**
     * @return array<string, array{
     *     request: array{query: string, variables: array},
     *     ids: list<string>,
     *     deleted: list<int>,
     *     rustDeleted?: list<int>
     * }>
     */
    public static function all(): array
    {
        $deleteNotes = <<<'GRAPHQL'
            mutation DeleteNotes($ids: [ID!]!, $take: Int) {
                notes: deleteNotes(ids: $ids, take: $take) { id }
            }
            GRAPHQL;

        $restoreNotes = <<<'GRAPHQL'
            mutation RestoreNotes($ids: [ID!]!, $take: Int) {
                notes: restoreNotes(ids: $ids, take: $take) { id }
            }
            GRAPHQL;

        return [
            'Delete the two selected notes' => [
                'request' => [
                    'query' => $deleteNotes,
                    'variables' => ['ids' => ['11', '22']],
                ],
                'ids' => ['22', '11'],
                'deleted' => [11, 22, 33, 55, 66],
            ],
            'Limited delete returns one ID (PHP deletes both matches, Rust deletes one)' => [
                'request' => [
                    'query' => $deleteNotes,
                    'variables' => ['ids' => ['11', '22'], 'take' => 1],
                ],
                'ids' => ['22'],
                'deleted' => [11, 22, 33, 55, 66],
                'rustDeleted' => [22, 33, 55, 66],
            ],
            'Restore the two selected notes' => [
                'request' => [
                    'query' => $restoreNotes,
                    'variables' => ['ids' => ['33', '55']],
                ],
                'ids' => ['55', '33'],
                'deleted' => [66],
            ],
            'Limited restore returns one ID (PHP restores both matches, Rust restores one)' => [
                'request' => [
                    'query' => $restoreNotes,
                    'variables' => ['ids' => ['33', '55'], 'take' => 1],
                ],
                'ids' => ['55'],
                'deleted' => [66],
                'rustDeleted' => [33, 66],
            ],
            'Delete nothing for an empty list of keys' => [
                'request' => [
                    'query' => $deleteNotes,
                    'variables' => ['ids' => []],
                ],
                'ids' => [],
                'deleted' => [33, 55, 66],
            ],
        ];
    }
}
