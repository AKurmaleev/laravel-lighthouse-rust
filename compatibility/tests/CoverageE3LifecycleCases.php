<?php declare(strict_types=1);

namespace Compatibility;

/** Independent PHP expectations; no default-fill or lifecycle policy override. */
final class CoverageE3LifecycleCases
{
    public const SCHEMA = <<<'GRAPHQL'
        type Query { defaultNotes: [DefaultNote!]! @all }
        type DefaultNote { id: ID! title: String! label: String deleted_at: String }
        type Mutation {
            archive(ids: [ID!]! @whereKey, label: String @eq): [DefaultNote!]! @delete @orderBy(column: "id")
            restore(ids: [ID!]! @whereKey, label: String @eq): [DefaultNote!]! @restore @orderBy(column: "id")
            purge(ids: [ID!]! @whereKey, label: String @eq): [DefaultNote!]! @forceDelete @orderBy(column: "id")
            archiveOne(ids: [ID!]! @whereKey): DefaultNote @delete @orderBy(column: "id")
            restoreOne(ids: [ID!]! @whereKey): DefaultNote @restore @orderBy(column: "id")
            purgeOne(ids: [ID!]! @whereKey): DefaultNote @forceDelete @orderBy(column: "id")
        }
        GRAPHQL;

    public static function all(): array
    {
        return [
            'soft_cycle' => [
                self::s('archive', [11], [11], [11, 33]),
                self::s('archive', [11], [], [11, 33]),
                self::s('restore', [11], [11], [33]),
                self::s('restore', [11], [], [33], php: [11]),
            ],
            'permanent_cycle' => [
                self::s('archive', [11], [11], [11, 33]),
                self::s('purge', [11], [11], [33], [11]),
                self::s('purge', [11], [], [33], [11]),
                self::s('restore', [11], [], [33], [11]),
            ],
            'duplicate_mixed_cycle' => [
                self::s('archive', [11, 33, 11, 999], [11], [11, 33]),
                self::s('archive', [11, 33, 11, 999], [], [11, 33]),
                self::s('restore', [11, 33, 33, 999], [11, 33], []),
                self::s('restore', [11, 33, 33, 999], [], [], php: [11, 33]),
            ],
            'mixed_restore_retry' => [
                self::s('restore', [11, 33, 999], [33], [], php: [11, 33]),
                self::s('restore', [11, 33, 999], [], [], php: [11, 33]),
            ],
            'mixed_purge_retry' => [
                self::s('purge', [11, 33, 33, 999], [11, 33], [], [11, 33]),
                self::s('purge', [11, 33, 33, 999], [], [], [11, 33]),
            ],
            'single_delete_selection' => [
                self::s('archiveOne', [11, 22], [11], [11, 22, 33]),
                self::s('restore', [11], [11], [22, 33]),
            ],
            'single_restore_selection' => [
                self::s('restoreOne', [11, 33], [33], [], php: [11]),
                self::s('restoreOne', [11, 33], [], [], php: [11]),
            ],
            'single_purge_selection' => [
                self::s('purgeOne', [11, 33], [11], [], [11, 33]),
                self::s('restore', [33], [], [], [11, 33]),
            ],
            'filtered_cycle' => [
                self::s('archive', [11, 33], [], [33], label: 'deleted-sentinel'),
                self::s('restore', [11, 33], [33], [], label: 'deleted-sentinel'),
                self::s('purge', [11, 33], [33], [], [33], label: 'deleted-sentinel'),
            ],
        ];
    }

    private static function s(string $field, array $ids, array $returned, array $deleted, array $removed = [], ?array $php = null, ?string $label = null): array
    {
        return [
            'field' => $field,
            'ids' => $ids,
            'native_ids' => $returned,
            'php_ids' => $php ?? $returned,
            'deleted' => $deleted,
            'removed' => $removed,
            'label' => $label,
        ];
    }

    public static function query(array $step): string
    {
        $ids = implode(', ', $step['ids']);
        $label = $step['label'] === null ? '' : ', label: '.json_encode($step['label'], JSON_THROW_ON_ERROR);
        return 'mutation { notes: '.$step['field'].'(ids: ['.$ids.']'.$label.') { id title label deleted_at } }';
    }
}
