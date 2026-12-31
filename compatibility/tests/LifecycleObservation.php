<?php declare(strict_types=1);

namespace Compatibility;

use InvalidArgumentException;
use JsonException;
use stdClass;

/** Keeps JSON types and raw response bytes for the lifecycle comparison. */
final class LifecycleObservation
{
    public static function capture(int $status, array $bytes, array $before, array $after): stdClass
    {
        if (! array_is_list($bytes)) {
            throw new InvalidArgumentException('Response bytes must be a list.');
        }
        foreach ($bytes as $byte) {
            if (! is_int($byte) || $byte < 0 || $byte > 255) {
                throw new InvalidArgumentException('Invalid response byte.');
            }
        }
        $body = null;
        $decodeError = null;
        try {
            // Object decode preserves {}, [], numeric-key objects and explicit null.
            $body = json_decode($bytes === [] ? '' : pack('C*', ...$bytes), flags: JSON_THROW_ON_ERROR);
        } catch (JsonException $error) {
            $decodeError = $error->getMessage();
        }
        return (object) [
            'status' => $status,
            'body' => $body,
            'body_bytes' => $bytes,
            'decode_error' => $decodeError,
            'before' => $before,
            'after' => $after,
        ];
    }

    public static function canonical(mixed $value): array
    {
        if ($value instanceof stdClass) {
            $members = [];
            foreach (get_object_vars($value) as $key => $member) {
                $members[] = [(string) $key, self::canonical($member)];
            }
            usort($members, static fn (array $a, array $b): int => strcmp($a[0], $b[0]));
            return ['object', $members];
        }
        if (is_array($value)) {
            if (! array_is_list($value)) {
                throw new InvalidArgumentException('Use object-decoded JSON, not associative maps.');
            }
            return ['list', array_map(self::canonical(...), $value)];
        }
        if ($value === null || is_bool($value) || is_int($value) || is_float($value) || is_string($value)) {
            return [get_debug_type($value), $value];
        }
        throw new InvalidArgumentException('Not a JSON value.');
    }
}
