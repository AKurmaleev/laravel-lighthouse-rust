<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Support\Carbon;
use PHPUnit\Framework\Assert;
use stdClass;

final class NoteAssertions
{
    private const LABELS = [11 => null, 22 => 'blue', 33 => 'blue', 44 => 'green', 55 => null, 66 => 'green'];

    /**
     * @param  list<string>  $ids
     * @param  list<int>  $deleted
     */
    public static function assertMutation(string $engine, stdClass $result, array $ids, array $deleted): void
    {
        $notes = array_map(static fn (string $id): array => ['id' => $id], $ids);
        self::assertResponse($engine, $result, ['notes' => $notes]);

        $before = self::assertInitialState($engine, $result->before);
        $after = self::assertRows("$engine after", $result->after);
        Assert::assertSame($deleted, array_keys($after), "$engine deleted IDs after the mutation");
        foreach (['title', 'tags'] as $column) {
            Assert::assertSame(
                array_column($result->before, $column, 'id'),
                array_column($result->after, $column, 'id'),
                "$engine changed $column during the mutation",
            );
        }

        // Compare existing timestamps exactly. The two apps set new ones independently.
        foreach ($before as $id => $timestamp) {
            if (isset($after[$id])) {
                Assert::assertSame($timestamp, $after[$id], "$engine changed the deletion time of note $id");
            }
        }
    }

    /**
     * @param  list<string>  $ids
     * @param  list<int>  $removed
     */
    public static function assertForceDelete(string $engine, stdClass $result, array $ids, array $removed): void
    {
        $notes = array_map(static fn (string $id): array => ['id' => $id], $ids);
        self::assertResponse($engine, $result, ['notes' => $notes]);

        self::assertInitialState($engine, $result->before);
        $remaining = array_column($result->before, null, 'id');
        foreach ($removed as $id) {
            Assert::assertArrayHasKey($id, $remaining, "$engine cannot remove missing note $id");
            unset($remaining[$id]);
        }

        self::assertSameRows(array_values($remaining), $result->after, "$engine remaining notes after force delete");
    }

    /**
     * Check a library request: the response, the rows each table gained and lost, and that no note changed.
     *
     * @param  array{data: mixed, errors?: list<array<string, mixed>>, add?: array<string, list<array>>, drop?: array<string, list<array>>}  $expected
     */
    public static function assertLibrary(string $engine, stdClass $result, array $expected): void
    {
        if (isset($expected['errors'])) {
            Assert::assertSame(200, $result->status, "$engine HTTP status");

            // PHP omits `data` where Rust sends `null`. Both mean that the request returned nothing.
            $actual = ['data' => $result->body->data ?? null, 'errors' => []];
            foreach ($result->body->errors ?? [] as $error) {
                $summary = ['message' => $error->message, 'path' => $error->path ?? null];
                if (isset($error->extensions->validation)) {
                    $summary['validation'] = (array) $error->extensions->validation;
                }
                $actual['errors'][] = $summary;
            }

            Assert::assertSame(
                json_encode(['data' => $expected['data'], 'errors' => $expected['errors']], JSON_THROW_ON_ERROR | JSON_PRETTY_PRINT),
                json_encode($actual, JSON_THROW_ON_ERROR | JSON_PRETTY_PRINT),
                "$engine GraphQL response",
            );
        } else {
            self::assertResponse($engine, $result, $expected['data']);
        }

        self::assertSameRows($result->before, $result->after, "$engine changed notes");

        foreach (get_object_vars($result->tables_before) as $table => $rows) {
            foreach ($expected['drop'][$table] ?? [] as $row) {
                $index = array_search($row, $rows, true);
                Assert::assertNotFalse($index, "$engine $table had no row ".json_encode($row));
                array_splice($rows, $index, 1);
            }

            array_push($rows, ...($expected['add'][$table] ?? []));
            // snapshot.sql orders every table by its leading columns, which are unique.
            usort($rows, static fn (array $a, array $b): int => $a <=> $b);

            Assert::assertSame($rows, $result->tables_after->{$table}, "$engine $table rows");
        }
    }

    public static function assertSameTables(stdClass $expected, stdClass $actual): void
    {
        Assert::assertSame(get_object_vars($expected), get_object_vars($actual), 'PHP and Rust started with different rows.');
    }

    public static function assertRejectedMutation(string $engine, stdClass $result, string $message): void
    {
        self::assertErrorResponse($engine, $result, ['notes' => null], $message);
        self::assertInitialState($engine, $result->before);
        self::assertSameRows($result->before, $result->after, "$engine changed notes during a rejected mutation");
    }

    /**
     * @param  array<string, mixed>  $expected  Expected data for a single root field.
     * @param  list<string|int>|null  $path
     */
    private static function assertErrorResponse(
        string $engine,
        stdClass $result,
        array $expected,
        string $message,
        ?array $path = null,
    ): void {
        Assert::assertSame(200, $result->status, "$engine HTTP status");

        $data = $result->body->data ?? null;
        Assert::assertInstanceOf(stdClass::class, $data, "$engine GraphQL data shape");
        Assert::assertSame($expected, get_object_vars($data), "$engine GraphQL data fields");

        $errors = $result->body->errors ?? null;
        Assert::assertIsArray($errors, "$engine GraphQL errors");
        Assert::assertCount(1, $errors, "$engine GraphQL error count");
        Assert::assertSame($message, $errors[0]->message ?? null, "$engine GraphQL error message");
        Assert::assertSame($path ?? [array_key_first($expected)], $errors[0]->path ?? null, "$engine GraphQL error path");
    }

    /** @param  list<array{id: string, label: ?string}>  $notes */
    public static function assertFilter(string $engine, stdClass $result, array $notes, ?string $error = null): void
    {
        self::assertRead($engine, $result, ['notes' => $error === null ? $notes : null], $error);
    }

    /**
     * @param  array<string, mixed>  $data
     * @param  list<string|int>|null  $errorPath
     */
    public static function assertRead(
        string $engine,
        stdClass $result,
        array $data,
        ?string $error = null,
        ?array $errorPath = null,
    ): void {
        if ($error === null) {
            self::assertResponse($engine, $result, $data);
        } else {
            self::assertErrorResponse($engine, $result, $data, $error, $errorPath);
        }

        self::assertInitialState($engine, $result->before);
        self::assertSameRows($result->before, $result->after, "$engine changed notes during a read");
    }

    /**
     * @param  list<stdClass>  $expected
     * @param  list<stdClass>  $actual
     */
    public static function assertSameRows(array $expected, array $actual, string $message): void
    {
        Assert::assertSame(array_map(get_object_vars(...), $expected), array_map(get_object_vars(...), $actual), $message);
    }

    /** @param  array<string, mixed>|stdClass|null  $data An empty object is written as `(object) []`. */
    private static function assertResponse(string $engine, stdClass $result, array|stdClass|null $data): void
    {
        Assert::assertSame(200, $result->status, "$engine HTTP status");
        Assert::assertSame(
            json_encode(['data' => $data], JSON_THROW_ON_ERROR | JSON_PRETTY_PRINT),
            json_encode($result->body, JSON_THROW_ON_ERROR | JSON_PRETTY_PRINT),
            "$engine GraphQL response",
        );
    }

    /**
     * @param  list<stdClass>  $rows
     * @return array<int, string>
     */
    private static function assertInitialState(string $engine, array $rows): array
    {
        $times = self::assertRows("$engine before", $rows);
        Assert::assertSame([33, 55, 66], array_keys($times), "$engine initially deleted IDs");

        return $times;
    }

    /**
     * @param  list<stdClass>  $rows
     * @return array<int, string>
     */
    private static function assertRows(string $state, array $rows): array
    {
        Assert::assertSame(array_keys(self::LABELS), array_column($rows, 'id'), "$state note IDs");
        Assert::assertSame(self::LABELS, array_column($rows, 'label', 'id'), "$state note labels");

        $times = array_column($rows, 'deleted_at', 'id');
        Assert::assertCount(count($rows), $times, "$state missing deleted_at value");

        $deleted = array_filter($times, static fn ($value): bool => $value !== null);
        Assert::assertContainsOnlyString($deleted, "$state deletion times");

        foreach ($deleted as $id => $timestamp) {
            Assert::assertTrue(
                Carbon::hasFormat($timestamp, 'Y-m-d H:i:s')
                    && Carbon::parse($timestamp, 'UTC')->toDateTimeString() === $timestamp,
                "$state invalid deleted_at for note $id: $timestamp",
            );
        }

        return $deleted;
    }
}
