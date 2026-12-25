<?php declare(strict_types=1);

namespace Compatibility;

final class MutationCases
{
    /**
     * @return array<string, array{
     *     request: array{query: string, variables: array},
     *     ids: list<string>,
     *     deleted: list<int>,
     *     rustDeleted?: list<int>,
     *     rustError?: string
     * }>
     */
    public static function softDeletesAndRestores(): array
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

        $deleteNotesByTitle = <<<'GRAPHQL'
            mutation DeleteNotesByTitle($ids: [ID!]) {
                notes: deleteNotesByTitle(ids: $ids, title: "Active note twenty-two") { id }
            }
            GRAPHQL;

        $restoreNotesByTitle = <<<'GRAPHQL'
            mutation RestoreNotesByTitle($ids: [ID!]) {
                notes: restoreNotesByTitle(ids: $ids, title: "Deleted note fifty-five") { id }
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
            'Delete with a zero limit returns no IDs (PHP deletes both matches, Rust deletes none)' => [
                'request' => [
                    'query' => $deleteNotes,
                    'variables' => ['ids' => ['11', '22'], 'take' => 0],
                ],
                'ids' => [],
                'deleted' => [11, 22, 33, 55, 66],
                'rustDeleted' => [33, 55, 66],
            ],
            'Restore with a zero limit returns no IDs (PHP restores both matches, Rust restores none)' => [
                'request' => [
                    'query' => $restoreNotes,
                    'variables' => ['ids' => ['33', '55'], 'take' => 0],
                ],
                'ids' => [],
                'deleted' => [66],
                'rustDeleted' => [33, 55, 66],
            ],

            'Delete by title within the selected IDs' => [
                'request' => ['query' => $deleteNotesByTitle, 'variables' => ['ids' => ['11', '22']]],
                'ids' => ['22'],
                'deleted' => [22, 33, 55, 66],
            ],
            'Delete by title with omitted IDs (PHP deletes the match, Rust rejects the mutation)' => [
                'request' => ['query' => $deleteNotesByTitle, 'variables' => []],
                'ids' => ['22'],
                'deleted' => [22, 33, 55, 66],
                'rustError' => 'Provide a key for this mutation.',
            ],
            'Delete by title with null IDs matches nothing' => [
                'request' => ['query' => $deleteNotesByTitle, 'variables' => ['ids' => null]],
                'ids' => [],
                'deleted' => [33, 55, 66],
            ],
            'Delete by title with an empty ID list matches nothing' => [
                'request' => ['query' => $deleteNotesByTitle, 'variables' => ['ids' => []]],
                'ids' => [],
                'deleted' => [33, 55, 66],
            ],
            'Delete by title with a disjoint ID list matches nothing' => [
                'request' => ['query' => $deleteNotesByTitle, 'variables' => ['ids' => ['11']]],
                'ids' => [],
                'deleted' => [33, 55, 66],
            ],

            'Restore by title within the selected IDs' => [
                'request' => ['query' => $restoreNotesByTitle, 'variables' => ['ids' => ['33', '55']]],
                'ids' => ['55'],
                'deleted' => [33, 66],
            ],
            'Restore by title with omitted IDs (PHP restores the match, Rust rejects the mutation)' => [
                'request' => ['query' => $restoreNotesByTitle, 'variables' => []],
                'ids' => ['55'],
                'deleted' => [33, 66],
                'rustError' => 'Provide a key for this mutation.',
            ],
            'Restore by title with null IDs matches nothing' => [
                'request' => ['query' => $restoreNotesByTitle, 'variables' => ['ids' => null]],
                'ids' => [],
                'deleted' => [33, 55, 66],
            ],
            'Restore by title with an empty ID list matches nothing' => [
                'request' => ['query' => $restoreNotesByTitle, 'variables' => ['ids' => []]],
                'ids' => [],
                'deleted' => [33, 55, 66],
            ],
            'Restore by title with a disjoint ID list matches nothing' => [
                'request' => ['query' => $restoreNotesByTitle, 'variables' => ['ids' => ['33']]],
                'ids' => [],
                'deleted' => [33, 55, 66],
            ],
        ];
    }

    /**
     * @return array<string, array{
     *     request: array{query: string, variables: array},
     *     ids: list<string>,
     *     removed: list<int>,
     *     rustRemoved?: list<int>
     * }>
     */
    public static function forceDeletes(): array
    {
        $forceDeleteNotes = <<<'GRAPHQL'
            mutation ForceDeleteNotes($ids: [ID!]!, $take: Int) {
                notes: forceDeleteNotes(ids: $ids, take: $take) { id }
            }
            GRAPHQL;

        $forceDeleteNotesByIds = <<<'GRAPHQL'
            mutation ForceDeleteNotesByIds($trashed: Trashed) {
                notes: forceDeleteNotesByIds(ids: [22, 33], trashed: $trashed) { id }
            }
            GRAPHQL;

        $forceDeleteWithoutScope = <<<'GRAPHQL'
            mutation ForceDeleteWithoutScope($trashed: Trashed) {
                notes: forceDeleteNotesByIds(ids: [22, 33], trashed: $trashed, unscoped: true) { id }
            }
            GRAPHQL;

        $forceDeleteFilteredNotes = <<<'GRAPHQL'
            mutation ForceDeleteFilteredNotes($mode: Trashed, $trashed: Trashed) {
                notes: forceDeleteFilteredNotes(ids: [22, 33], mode: $mode, trashed: $trashed) { id }
            }
            GRAPHQL;

        return [
            'Force delete an active note and a soft-deleted note' => [
                'request' => [
                    'query' => $forceDeleteNotes,
                    'variables' => ['ids' => ['22', '33']],
                ],
                'ids' => ['33', '22'],
                'removed' => [22, 33],
            ],
            'Force delete nothing for an empty list of keys' => [
                'request' => [
                    'query' => $forceDeleteNotes,
                    'variables' => ['ids' => []],
                ],
                'ids' => [],
                'removed' => [],
            ],
            'Limited force delete returns one ID (PHP removes both matches, Rust removes one)' => [
                'request' => [
                    'query' => $forceDeleteNotes,
                    'variables' => ['ids' => ['22', '33'], 'take' => 1],
                ],
                'ids' => ['33'],
                'removed' => [22, 33],
                'rustRemoved' => [33],
            ],
            'Force delete with a zero limit returns no IDs (PHP removes both matches, Rust removes none)' => [
                'request' => [
                    'query' => $forceDeleteNotes,
                    'variables' => ['ids' => ['22', '33'], 'take' => 0],
                ],
                'ids' => [],
                'removed' => [22, 33],
                'rustRemoved' => [],
            ],

            '@forceDelete uses the WITHOUT default when trashed is absent' => [
                'request' => [
                    'query' => 'mutation { notes: forceDeleteNotesByIds(ids: [22, 33]) { id } }',
                    'variables' => [],
                ],
                'ids' => ['22'],
                'removed' => [22],
            ],
            '@forceDelete uses the WITHOUT default with an omitted variable' => [
                'request' => ['query' => $forceDeleteNotesByIds, 'variables' => []],
                'ids' => ['22'],
                'removed' => [22],
            ],
            '@forceDelete with explicit null removes both matching notes' => [
                'request' => ['query' => $forceDeleteNotesByIds, 'variables' => ['trashed' => null]],
                'ids' => ['33', '22'],
                'removed' => [22, 33],
            ],
            '@forceDelete removes only the active note for WITHOUT' => [
                'request' => ['query' => $forceDeleteNotesByIds, 'variables' => ['trashed' => 'WITHOUT']],
                'ids' => ['22'],
                'removed' => [22],
            ],
            '@forceDelete removes both matching notes for WITH' => [
                'request' => ['query' => $forceDeleteNotesByIds, 'variables' => ['trashed' => 'WITH']],
                'ids' => ['33', '22'],
                'removed' => [22, 33],
            ],
            '@forceDelete removes only the soft-deleted note for ONLY' => [
                'request' => ['query' => $forceDeleteNotesByIds, 'variables' => ['trashed' => 'ONLY']],
                'ids' => ['33'],
                'removed' => [33],
            ],
            '@forceDelete keeps the WITHOUT default when SoftDeletingScope is disabled' => [
                'request' => ['query' => $forceDeleteWithoutScope, 'variables' => []],
                'ids' => ['22'],
                'removed' => [22],
            ],
            '@forceDelete keeps explicit WITHOUT when SoftDeletingScope is disabled' => [
                'request' => ['query' => $forceDeleteWithoutScope, 'variables' => ['trashed' => 'WITHOUT']],
                'ids' => ['22'],
                'removed' => [22],
            ],
            '@forceDelete uses the ONLY default with an omitted variable and no @whereKey' => [
                'request' => [
                    'query' => <<<'GRAPHQL'
                        mutation ($trashed: Trashed) {
                            notes: forceDeleteNotesByLabel(label: "blue", trashed: $trashed) { id }
                        }
                        GRAPHQL,
                    'variables' => [],
                ],
                'ids' => ['33'],
                'removed' => [33],
            ],
            '@forceDelete keeps an explicit ONLY filter alongside the WITH default' => [
                'request' => ['query' => $forceDeleteFilteredNotes, 'variables' => ['mode' => 'ONLY']],
                'ids' => ['33'],
                'removed' => [33],
            ],
            '@forceDelete matches nothing when the WITHOUT default and ONLY conflict' => [
                'request' => ['query' => $forceDeleteFilteredNotes, 'variables' => ['trashed' => 'ONLY']],
                'ids' => [],
                'removed' => [],
            ],
        ];
    }
}
