<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Support\Carbon;
use PHPUnit\Framework\Assert;
use stdClass;

final class MutationAssertions
{
    /**
     * @param  list<string>  $ids
     * @param  list<int>  $deleted
     */
    public static function assertResult(string $engine, stdClass $result, array $ids, array $deleted): void
    {
        Assert::assertSame(200, $result->status, "$engine HTTP status");

        $notes = array_map(static fn (string $id): array => ['id' => $id], $ids);
        Assert::assertSame(
            json_encode(['data' => ['notes' => $notes]], JSON_THROW_ON_ERROR | JSON_PRETTY_PRINT),
            json_encode($result->body, JSON_THROW_ON_ERROR | JSON_PRETTY_PRINT),
            "$engine GraphQL response",
        );

        $before = self::deletionTimes("$engine before", $result->before);
        $after = self::deletionTimes("$engine after", $result->after);
        Assert::assertSame([33, 55, 66], array_keys($before), "$engine initially deleted IDs");
        Assert::assertSame($deleted, array_keys($after), "$engine deleted IDs after the mutation");
        Assert::assertSame(
            array_column($result->before, 'title', 'id'),
            array_column($result->after, 'title', 'id'),
            "$engine changed a note title",
        );

        // Compare existing timestamps exactly. The two apps set new ones independently.
        foreach ($before as $id => $timestamp) {
            if (isset($after[$id])) {
                Assert::assertSame($timestamp, $after[$id], "$engine changed the deletion time of note $id");
            }
        }
    }

    /**
     * @param  list<stdClass>  $rows
     * @return array<int, string>
     */
    private static function deletionTimes(string $state, array $rows): array
    {
        Assert::assertSame([11, 22, 33, 44, 55, 66], array_column($rows, 'id'), "$state note IDs");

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
