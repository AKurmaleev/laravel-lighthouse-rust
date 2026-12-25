<?php declare(strict_types=1);

namespace Compatibility;

final class ModelReadCases
{
    /**
     * @return array<string, array{
     *     request: array{query: string, variables: array},
     *     data: array<string, mixed>,
     *     rustData?: array<string, mixed>,
     *     error?: string
     * }>
     */
    public static function all(): array
    {
        $find = 'query ($pattern: String) { findNote(pattern: $pattern) { id title label } }';
        $first = 'query ($pattern: String) { firstNote(pattern: $pattern) { id title label } }';
        $count = 'query ($pattern: String) { countNotes(pattern: $pattern) }';
        $sum = 'query ($pattern: String) { sumNoteIds(pattern: $pattern) }';

        $deleted = ['pattern' => 'Deleted%'];
        $one = ['pattern' => 'Active note twenty-two'];
        $two = ['pattern' => 'Active%'];
        $note = ['id' => '22', 'title' => 'Active note twenty-two', 'label' => 'blue'];

        $case = static fn (string $query, array $variables, array $data): array => [
            'request' => ['query' => $query, 'variables' => $variables],
            'data' => $data,
        ];

        return [
            '@find returns null when only deleted notes match' => $case($find, $deleted, ['findNote' => null]),
            '@find returns the only match' => $case($find, $one, ['findNote' => $note]),
            '@find rejects multiple matches' => $case($find, $two, ['findNote' => null]) + [
                'error' => 'The query returned more than one result.',
            ],

            '@first returns null when only deleted notes match' => $case($first, $deleted, ['firstNote' => null]),
            '@first returns the only match' => $case($first, $one, ['firstNote' => $note]),
            '@first respects descending ID order' => $case($first, $two, ['firstNote' => $note]),

            '@count excludes deleted notes' => $case($count, $deleted, ['countNotes' => 0]),
            '@count returns one for a single match' => $case($count, $one, ['countNotes' => 1]),
            '@count includes both matches' => $case($count, $two, ['countNotes' => 2]),

            '@aggregate SUM with only deleted matches (PHP 0, Rust null)' => $case(
                $sum, $deleted, ['sumNoteIds' => 0],
            ) + ['rustData' => ['sumNoteIds' => null]],
            '@aggregate SUM with no matching title (PHP 0, Rust null)' => $case(
                '{ sumNoteIds(pattern: "Absent title") }', [], ['sumNoteIds' => 0],
            ) + ['rustData' => ['sumNoteIds' => null]],
            '@aggregate SUM returns the only matching ID' => $case($sum, $one, ['sumNoteIds' => 22]),
            '@aggregate SUM adds both matching IDs' => $case($sum, $two, ['sumNoteIds' => 33]),
            '@aggregate SUM includes all active notes without a filter' => $case(
                '{ sumNoteIds }', [], ['sumNoteIds' => 77],
            ),
        ];
    }
}
