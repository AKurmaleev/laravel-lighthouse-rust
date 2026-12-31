<?php declare(strict_types=1);

namespace Compatibility;

use PHPUnit\Framework\TestCase;

/** Checks the JSON capture and comparison helpers. */
final class LifecycleObservationTest extends TestCase
{
    public function test_json_comparison_preserves_types_presence_and_order(): void
    {
        $value = static fn (string $json): mixed => json_decode($json, flags: JSON_THROW_ON_ERROR);
        foreach ([['{}', '[]'], ['{"0":"x"}', '["x"]'], ['[1,2]', '[2,1]'], ['null', '{}'], ['{"x":null}', '{}'], ['1', '1.0'], ['1', '"1"']] as [$a, $b]) {
            self::assertNotSame(LifecycleObservation::canonical($value($a)), LifecycleObservation::canonical($value($b)), "$a versus $b");
        }
        self::assertSame(
            LifecycleObservation::canonical($value('{"b":[],"a":{"x":null}}')),
            LifecycleObservation::canonical($value('{"a":{"x":null},"b":[]}')),
        );
        self::assertSame('{}', json_encode($value('{}'), JSON_THROW_ON_ERROR));
        self::assertSame('[]', json_encode($value('[]'), JSON_THROW_ON_ERROR));
        self::assertSame('1.0', json_encode($value('1.0'), JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION));
    }

    public function test_raw_capture_and_error_evidence_do_not_imply_rollback(): void
    {
        $invalid = LifecycleObservation::capture(500, [255], [], []);
        self::assertSame([255], $invalid->body_bytes);
        self::assertNotNull($invalid->decode_error);
    }
}
