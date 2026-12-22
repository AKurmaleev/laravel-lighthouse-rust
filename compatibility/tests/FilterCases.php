<?php declare(strict_types=1);

namespace Compatibility;

final class FilterCases
{
    /**
     * @return array<string, array{
     *     request: array{query: string, variables: array},
     *     notes: list<array{id: string, label: ?string, comments?: list<array{id: string}>}>
     * }>
     */
    public static function all(): array
    {
        $unlabeled = ['id' => '11', 'label' => null];
        $blue = ['id' => '22', 'label' => 'blue'];
        $green = ['id' => '44', 'label' => 'green'];
        $all = [$unlabeled, $blue, $green];
        $labeled = [$blue, $green];

        $nullFilters = <<<'GRAPHQL'
            query Notes($isNull: Boolean, $isNotNull: Boolean) {
                notes(labelIsNull: $isNull, labelIsNotNull: $isNotNull) { id label }
            }
            GRAPHQL;
        $withDefault = 'query ($isNull: Boolean = true) { notes(labelIsNull: $isNull) { id label } }';
        $byLabel = 'query ($label: String) { notes(label: $label) { id label } }';
        $ignoreNull = 'query ($label: String) { notes(optionalLabel: $label) { id label } }';
        $byKey = 'query ($ids: [ID!]) { notes: notesWithLabel(ids: $ids) { id label } }';

        $case = static fn (string $query, array $variables, array $notes): array => [
            'request' => ['query' => $query, 'variables' => $variables],
            'notes' => $notes,
        ];

        $withComments = [
            $unlabeled + ['comments' => [['id' => '104'], ['id' => '101']]],
            $blue + ['comments' => [['id' => '103'], ['id' => '102']]],
            $green + ['comments' => []],
        ];

        return [
            'Omitting both null filters returns all active notes' => $case($nullFilters, [], $all),
            '@whereNull with true selects unlabeled notes' => $case($nullFilters, ['isNull' => true], [$unlabeled]),
            '@whereNull with false selects labeled notes' => $case($nullFilters, ['isNull' => false], $labeled),
            '@whereNull ignores null' => $case($nullFilters, ['isNull' => null], $all),
            '@whereNotNull with true selects labeled notes' => $case($nullFilters, ['isNotNull' => true], $labeled),
            '@whereNotNull with false selects unlabeled notes' => $case($nullFilters, ['isNotNull' => false], [$unlabeled]),
            '@whereNotNull ignores null' => $case($nullFilters, ['isNotNull' => null], $all),
            'Conflicting null filters match nothing' => $case($nullFilters, ['isNull' => true, 'isNotNull' => true], []),
            'An omitted variable uses its default' => $case($withDefault, [], [$unlabeled]),
            'An explicit null overrides the default' => $case($withDefault, ['isNull' => null], $all),

            '@eq with null selects unlabeled notes' => $case($byLabel, ['label' => null], [$unlabeled]),
            '@eq matches the given label' => $case($byLabel, ['label' => 'blue'], [$blue]),
            '@where with ignoreNull skips null' => $case($ignoreNull, ['label' => null], $all),
            '@where with ignoreNull still matches a label' => $case($ignoreNull, ['label' => 'blue'], [$blue]),

            'Omitting IDs keeps the fixed @whereNotNull filter' => $case($byKey, [], $labeled),
            '@whereKey with null matches nothing' => $case($byKey, ['ids' => null], []),
            '@whereKey with an empty list matches nothing' => $case($byKey, ['ids' => []], []),
            '@whereKey narrows the labeled notes' => $case($byKey, ['ids' => ['11', '22', '33']], [$blue]),

            // Use literals on a field without @whereKey, which has its own list coercion.
            '@in ignores null' => $case('{ notes(labels: null) { id label } }', [], $all),
            '@in with an empty list matches nothing' => $case('{ notes(labels: []) { id label } }', [], []),
            '@in accepts a single value' => $case('{ notes(labels: "blue") { id label } }', [], [$blue]),
            '@in accepts a one-item list' => $case('{ notes(labels: ["blue"]) { id label } }', [], [$blue]),

            '@notIn ignores null' => $case('{ notes(excludedLabels: null) { id label } }', [], $all),
            '@notIn with an empty list matches all' => $case('{ notes(excludedLabels: []) { id label } }', [], $all),
            '@notIn accepts a single value' => $case('{ notes(excludedLabels: "blue") { id label } }', [], [$green]),
            '@notIn accepts a one-item list' => $case('{ notes(excludedLabels: ["blue"]) { id label } }', [], [$green]),

            '@orderBy sorts comments within each note' => $case(
                '{ notes { id label comments { id } } }', [], $withComments,
            ),
            '@lazyLoad preserves @orderBy on comments within each note' => $case(
                '{ notes: notesWithComments { id label comments { id } } }', [], $withComments,
            ),
        ];
    }
}
