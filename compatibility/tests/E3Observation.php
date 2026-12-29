<?php declare(strict_types=1);

namespace Compatibility;

use InvalidArgumentException;
use JsonException;
use stdClass;

/** Fixture-only JSON preservation and conservative response classification. */
final class E3Observation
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

    public static function classify(stdClass $observation): array
    {
        $envelope = self::envelope($observation->body, $observation->decode_error);
        $kind = $observation->status >= 500
            ? 'server_failure'
            : ($observation->status !== 200 ? 'transport_failure' : $envelope);
        return [
            'kind' => $kind,
            'envelope' => $envelope,
            'successful_envelope' => $kind === 'success',
            // A well-formed GraphQL error does not establish a client-safe/default cause.
            'requires_attribution' => in_array($envelope, ['graphql_rejection', 'graphql_execution_error', 'partial_data_failure'], true),
            'default_rejection' => false,
            'rows_unchanged' => self::canonical($observation->before) === self::canonical($observation->after),
        ];
    }

    private static function envelope(mixed $body, ?string $decodeError): string
    {
        if ($decodeError !== null) {
            return 'malformed_json';
        }
        if (! ($body instanceof stdClass) || (! property_exists($body, 'data') && ! property_exists($body, 'errors'))) {
            return 'non_graphql_payload';
        }
        if (array_diff(array_keys(get_object_vars($body)), ['data', 'errors', 'extensions']) !== []
            || (property_exists($body, 'extensions') && ! ($body->extensions instanceof stdClass))) {
            return 'malformed_graphql_envelope';
        }
        if (property_exists($body, 'data') && $body->data !== null && ! ($body->data instanceof stdClass)) {
            return 'malformed_graphql_data';
        }
        if (property_exists($body, 'errors')) {
            if (! self::validErrors($body->errors)) {
                return 'malformed_errors';
            }
            if (property_exists($body, 'data') && $body->data instanceof stdClass) {
                foreach (get_object_vars($body->data) as $value) {
                    if ($value !== null) {
                        return 'partial_data_failure';
                    }
                }
                return 'graphql_execution_error';
            }
            foreach ($body->errors as $error) {
                if (property_exists($error, 'path')) {
                    return 'graphql_execution_error';
                }
            }
            return 'graphql_rejection';
        }
        if (! ($body->data instanceof stdClass) || ! property_exists($body->data, 'save') || ! ($body->data->save instanceof stdClass)) {
            return 'missing_success_data';
        }
        $save = $body->data->save;
        foreach (['id', 'title', 'label', 'deleted_at'] as $field) {
            if (! property_exists($save, $field)) {
                return 'missing_success_fields';
            }
        }
        if (array_keys(get_object_vars($body->data)) !== ['save']
            || ! is_string($save->id) || ! is_string($save->title)
            || ($save->label !== null && ! is_string($save->label))
            || ($save->deleted_at !== null && ! is_string($save->deleted_at))) {
            return 'malformed_success_data';
        }
        return 'success';
    }

    private static function validErrors(mixed $errors): bool
    {
        if (! is_array($errors) || ! array_is_list($errors) || $errors === []) {
            return false;
        }
        foreach ($errors as $error) {
            if (! ($error instanceof stdClass) || ! property_exists($error, 'message') || ! is_string($error->message)
                || (property_exists($error, 'extensions') && ! ($error->extensions instanceof stdClass))) {
                return false;
            }
            if (property_exists($error, 'path')) {
                if (! is_array($error->path) || ! array_is_list($error->path) || $error->path === []) {
                    return false;
                }
                foreach ($error->path as $part) {
                    if (! is_string($part) && (! is_int($part) || $part < 0)) {
                        return false;
                    }
                }
            }
            if (property_exists($error, 'locations')) {
                if (! is_array($error->locations) || ! array_is_list($error->locations) || $error->locations === []) {
                    return false;
                }
                foreach ($error->locations as $location) {
                    if (! ($location instanceof stdClass) || ! property_exists($location, 'line') || ! property_exists($location, 'column')
                        || ! is_int($location->line) || $location->line < 1 || ! is_int($location->column) || $location->column < 1) {
                        return false;
                    }
                }
            }
        }
        return true;
    }
}
