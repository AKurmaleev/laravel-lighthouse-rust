<?php declare(strict_types=1);

namespace Compatibility;

use PHPUnit\Framework\AssertionFailedError;
use PHPUnit\Framework\TestCase;
use stdClass;

final class NoteAssertionsTest extends TestCase
{
    private const FIND_ERROR = 'The query returned more than one result.';

    private const MISSING_KEY_ERROR = 'Provide a key for this mutation.';

    public function test_rejects_an_unexpected_response_id(): void
    {
        $result = $this->limitedDelete();
        $result->body->data->notes[0]->id = '11';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('GraphQL response');
        NoteAssertions::assertMutation('Rust', $result, ['22'], [22, 33, 55, 66]);
    }

    public function test_rejects_a_missing_control_row(): void
    {
        $result = $this->limitedDelete();
        array_splice($result->after, 3, 1);

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('after note IDs');
        NoteAssertions::assertMutation('Rust', $result, ['22'], [22, 33, 55, 66]);
    }

    public function test_rejects_an_extra_write_behind_a_valid_response(): void
    {
        $result = $this->limitedDelete();
        $result->after[0]->deleted_at = '2026-01-02 12:00:00';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('deleted IDs after the mutation');
        NoteAssertions::assertMutation('Rust', $result, ['22'], [22, 33, 55, 66]);
    }

    public function test_force_delete_rejects_a_soft_delete(): void
    {
        $result = $this->limitedDelete();

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('after force delete');
        NoteAssertions::assertForceDelete('Rust', $result, ['22'], [22]);
    }

    public function test_force_delete_rejects_removing_the_wrong_row(): void
    {
        $result = $this->withNotes([['id' => '33']]);
        array_splice($result->after, 1, 1);

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('after force delete');
        NoteAssertions::assertForceDelete('Rust', $result, ['33'], [33]);
    }

    public function test_force_delete_rejects_changes_to_a_remaining_row(): void
    {
        $result = $this->withNotes([['id' => '33']]);
        array_splice($result->after, 2, 1);
        $result->after[0]->title = 'Changed title';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('after force delete');
        NoteAssertions::assertForceDelete('Rust', $result, ['33'], [33]);
    }

    public function test_rejects_a_placeholder_instead_of_a_deletion_time(): void
    {
        $result = $this->limitedDelete();
        $result->after[1]->deleted_at = 'NULL';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('invalid deleted_at for note 22');
        NoteAssertions::assertMutation('Rust', $result, ['22'], [22, 33, 55, 66]);
    }

    public function test_rejects_a_changed_label_after_a_mutation(): void
    {
        $result = $this->limitedDelete();
        $result->after[3]->label = 'blue';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('after note labels');
        NoteAssertions::assertMutation('Rust', $result, ['22'], [22, 33, 55, 66]);
    }

    public function test_rejects_changed_tags_after_a_mutation(): void
    {
        $result = $this->limitedDelete();
        $result->after[0]->tags = '["changed"]';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('changed tags');
        NoteAssertions::assertMutation('Rust', $result, ['22'], [22, 33, 55, 66]);
    }

    public function test_rejects_a_missing_label_when_null_is_expected(): void
    {
        $result = $this->withNotes([['id' => '11']]);

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('GraphQL response');
        NoteAssertions::assertFilter('Rust', $result, [['id' => '11', 'label' => null]]);
    }

    public function test_rejects_an_extra_deleted_note_in_a_filtered_response(): void
    {
        $blue = ['id' => '22', 'label' => 'blue'];
        $result = $this->withNotes([$blue, ['id' => '33', 'label' => 'blue']]);

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('GraphQL response');
        NoteAssertions::assertFilter('Rust', $result, [$blue]);
    }

    public function test_rejects_a_write_to_a_deleted_note_during_a_read(): void
    {
        $result = $this->withNotes([]);
        $result->after[5]->deleted_at = '2026-01-02 12:00:00';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('changed notes during a read');
        NoteAssertions::assertFilter('Rust', $result, []);
    }

    public function test_read_rejects_null_when_sum_is_zero(): void
    {
        $result = $this->withNotes([]);
        $result->body->data = (object) ['sumNoteIds' => null];

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('GraphQL response');
        NoteAssertions::assertRead('Rust', $result, ['sumNoteIds' => 0]);
    }

    public function test_read_rejects_an_incorrect_find_error_path(): void
    {
        $result = $this->failedFind();
        $result->body->errors[0]->path = ['otherField'];

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('GraphQL error path');
        NoteAssertions::assertRead('Rust', $result, ['findNote' => null], self::FIND_ERROR);
    }

    public function test_read_rejects_a_truncated_relation_error_path(): void
    {
        $result = $this->withNotes([]);
        $result->body->data = (object) ['firstNote' => null];
        $result->body->errors = [(object) ['message' => 'Invalid page size.', 'path' => ['firstNote']]];

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('GraphQL error path');
        NoteAssertions::assertRead('Rust', $result, ['firstNote' => null], 'Invalid page size.', ['firstNote', 'reviewPage']);
    }

    public function test_read_rejects_the_wrong_total_despite_matching_ids(): void
    {
        $result = $this->withNotes([]);
        $result->body->data = (object) ['notePages' => (object) [
            'data' => [(object) ['id' => '22']],
            'paginatorInfo' => (object) ['total' => 3],
        ]];

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('GraphQL response');
        NoteAssertions::assertRead('Rust', $result, ['notePages' => [
            'data' => [['id' => '22']],
            'paginatorInfo' => ['total' => 1],
        ]]);
    }

    public function test_a_failed_find_must_leave_all_rows_unchanged(): void
    {
        $result = $this->failedFind();
        $result->after[0]->title = 'Changed despite read failure';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('changed notes during a read');
        NoteAssertions::assertRead('Rust', $result, ['findNote' => null], self::FIND_ERROR);
    }

    public function test_a_rejected_mutation_requires_an_explicit_null_result(): void
    {
        $result = $this->rejectedMutation();
        unset($result->body->data->notes);

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('Rust GraphQL data fields');
        NoteAssertions::assertRejectedMutation('Rust', $result, self::MISSING_KEY_ERROR);
    }

    public function test_a_rejected_mutation_requires_the_expected_error_message(): void
    {
        $result = $this->rejectedMutation();
        $result->body->errors[0]->message = 'Another error.';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('Rust GraphQL error message');
        NoteAssertions::assertRejectedMutation('Rust', $result, self::MISSING_KEY_ERROR);
    }

    public function test_a_rejected_mutation_checks_the_error_path(): void
    {
        $result = $this->rejectedMutation();
        $result->body->errors[0]->path = ['other'];

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('Rust GraphQL error path');
        NoteAssertions::assertRejectedMutation('Rust', $result, self::MISSING_KEY_ERROR);
    }

    public function test_a_rejected_mutation_allows_only_one_error(): void
    {
        $result = $this->rejectedMutation();
        $result->body->errors[] = clone $result->body->errors[0];

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('Rust GraphQL error count');
        NoteAssertions::assertRejectedMutation('Rust', $result, self::MISSING_KEY_ERROR);
    }

    public function test_a_rejected_mutation_must_leave_all_rows_unchanged(): void
    {
        $result = $this->rejectedMutation();
        $result->after[0]->title = 'Changed despite rejection';

        $this->expectException(AssertionFailedError::class);
        $this->expectExceptionMessage('Rust changed notes during a rejected mutation');
        NoteAssertions::assertRejectedMutation('Rust', $result, self::MISSING_KEY_ERROR);
    }

    private function limitedDelete(): stdClass
    {
        $result = $this->withNotes([['id' => '22']]);
        $result->after[1]->deleted_at = '2026-01-02 12:00:00';

        return $result;
    }

    private function failedFind(): stdClass
    {
        $result = $this->withNotes([]);
        $result->body->data = (object) ['findNote' => null];
        $result->body->errors = [(object) ['message' => self::FIND_ERROR, 'path' => ['findNote']]];

        return $result;
    }

    private function rejectedMutation(): stdClass
    {
        $result = $this->withNotes([]);
        $result->body->data->notes = null;
        $result->body->errors = [(object) [
            'message' => self::MISSING_KEY_ERROR,
            'path' => ['notes'],
        ]];

        return $result;
    }

    private function withNotes(array $notes): stdClass
    {
        $before = [];

        foreach ([11 => null, 22 => 'blue', 33 => 'blue', 44 => 'green', 55 => null, 66 => 'green'] as $id => $label) {
            $before[] = (object) [
                'id' => $id,
                'title' => "Note $id",
                'label' => $label,
                'deleted_at' => in_array($id, [33, 55, 66], true) ? '2026-01-01 12:00:00' : null,
                'tags' => '[]',
            ];
        }

        $after = array_map(static fn (stdClass $row): stdClass => clone $row, $before);
        $notes = array_map(static fn (array $note): stdClass => (object) $note, $notes);

        return (object) [
            'status' => 200,
            'body' => (object) ['data' => (object) ['notes' => $notes]],
            'before' => $before,
            'after' => $after,
        ];
    }
}
