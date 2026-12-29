<?php declare(strict_types=1);

namespace Compatibility;

final class DocumentValidationCases
{
    /**
     * Validation spans the complete document, before the selected operation can write.
     *
     * @return array<string, array{request: array{query: string, variables: array, operationName?: string}, expected: array, rust?: array}>
     */
    public static function all(): array
    {
        return [
            'A valid selected mutation runs when an unselected operation has a missing required variable' => [
                'request' => [
                    'query' => 'mutation Change { createTopic(name: "selected") { id name } } query Inspect($pattern: String!) { findNote(pattern: $pattern) { id } }',
                    'operationName' => 'Change',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => ['createTopic' => ['id' => '4', 'name' => 'selected']],
                    'add' => ['topics' => [[4, 'selected']]],
                ],
            ],
            'A fragment in another operation does not receive the selected variable value' => [
                'request' => [
                    'query' => 'mutation Change($v: String!) { createTopic(name: $v) { id } } query Inspect($v: Int!) { ...F } fragment F on Query { notes(afterId: $v) { id } }',
                    'operationName' => 'Change',
                    'variables' => ['v' => 'selected'],
                ],
                'expected' => [
                    'data' => ['createTopic' => ['id' => '4']],
                    'add' => ['topics' => [[4, 'selected']]],
                ],
            ],
            'An invalid list item beside an unselected variable prevents the mutation from writing' => [
                'request' => [
                    'query' => 'mutation Change($v: String!) { createTopic(name: $v) { id } } query Inspect($v: String!) { ...F } fragment F on Query { notes(labels: [$v, 3]) { id } }',
                    'operationName' => 'Change',
                    'variables' => ['v' => 'selected'],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [[
                        'message' => 'String cannot represent a non string value: 3',
                        'path' => null,
                    ]],
                ],
                'rust' => [
                    'data' => null,
                    'errors' => [[
                        'message' => 'Invalid value for argument "labels", expected type "[String!]"',
                        'path' => null,
                    ]],
                ],
            ],
            'A nested field conflict in an unselected operation prevents the selected mutation from writing' => [
                'request' => [
                    'query' => 'mutation Change { createTopic(name: "guarded") { id } } query Inspect { articles { writer { collision: id } writer { collision: name } } }',
                    'operationName' => 'Change',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [[
                        'message' => 'Fields "writer" conflict because subfields "collision" conflict because id and name are different fields. Use different aliases on the fields to fetch both if this was intentional.',
                        'path' => null,
                    ]],
                ],
                'rust' => [
                    'data' => null,
                    'errors' => [[
                        'message' => 'Fields "collision" conflict because "id" and "name" are different fields. Use different aliases on the fields to fetch both if this was intentional.',
                        'path' => null,
                    ]],
                ],
            ],
            'Multiple operations without operationName do not execute a mutation' => [
                'request' => [
                    'query' => 'mutation Change { createTopic(name: "unselected") { id } } query Inspect { articles { id } }',
                    'variables' => [],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [[
                        'message' => 'Must provide operation name if query contains multiple operations.',
                        'path' => null,
                    ]],
                ],
                'rust' => [
                    'data' => null,
                    'errors' => [[
                        'message' => 'Operation name required in request.',
                        'path' => null,
                    ]],
                ],
            ],
            'A supplied value does not make a nullable variable valid at a required position' => [
                'request' => [
                    'query' => 'mutation ($name: String) { createTopic(name: $name) { name } }',
                    'variables' => ['name' => 'provided'],
                ],
                'expected' => [
                    'data' => null,
                    'errors' => [[
                        'message' => 'Variable "$name" of type "String" used in position expecting type "String!".',
                        'path' => null,
                    ]],
                ],
            ],
        ];
    }
}
