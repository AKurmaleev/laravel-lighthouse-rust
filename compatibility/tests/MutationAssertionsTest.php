<?php declare(strict_types=1);

namespace Compatibility;

use PHPUnit\Framework\AssertionFailedError;
use PHPUnit\Framework\TestCase;
use stdClass;

final class MutationAssertionsTest extends TestCase
{
    public function test_rejects_an_unexpected_response_id(): void
    {
        $result = $this->limitedDelete();
        $result->body->data->notes[0]->id = '11';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('GraphQL response');
        MutationAssertions::assertResult('Rust', $result, ['22'], [22, 33, 55, 66]);
    }

    public function test_rejects_a_missing_control_row(): void
    {
        $result = $this->limitedDelete();
        array_splice($result->after, 3, 1);

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('after note IDs');
        MutationAssertions::assertResult('Rust', $result, ['22'], [22, 33, 55, 66]);
    }

    public function test_rejects_an_extra_write_behind_a_valid_response(): void
    {
        $result = $this->limitedDelete();
        $result->after[0]->deleted_at = '2026-01-02 12:00:00';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('deleted IDs after the mutation');
        MutationAssertions::assertResult('Rust', $result, ['22'], [22, 33, 55, 66]);
    }

    public function test_rejects_a_placeholder_instead_of_a_deletion_time(): void
    {
        $result = $this->limitedDelete();
        $result->after[1]->deleted_at = 'NULL';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('invalid deleted_at for note 22');
        MutationAssertions::assertResult('Rust', $result, ['22'], [22, 33, 55, 66]);
    }

    private function limitedDelete(): stdClass
    {
        $before = [];

        foreach ([11, 22, 33, 44, 55, 66] as $id) {
            $before[] = (object) [
                'id' => $id,
                'title' => "Note $id",
                'deleted_at' => in_array($id, [33, 55, 66], true) ? '2026-01-01 12:00:00' : null,
            ];
        }

        $after = array_map(static fn (stdClass $row): stdClass => clone $row, $before);
        $after[1]->deleted_at = '2026-01-02 12:00:00';

        return (object) [
            'status' => 200,
            'body' => (object) ['data' => (object) ['notes' => [(object) ['id' => '22']]]],
            'before' => $before,
            'after' => $after,
        ];
    }
}
