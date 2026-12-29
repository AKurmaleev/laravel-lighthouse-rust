<?php declare(strict_types=1);

namespace Compatibility;

use PHPUnit\Framework\TestCase;

/** Pure helper checks: no Testbench, database, Cargo child or comparison requests. */
final class E3ObservationTest extends TestCase
{
    public function test_json_comparison_preserves_types_presence_and_order(): void
    {
        $value = static fn (string $json): mixed => json_decode($json, flags: JSON_THROW_ON_ERROR);
        foreach ([['{}', '[]'], ['{"0":"x"}', '["x"]'], ['[1,2]', '[2,1]'], ['null', '{}'], ['{"x":null}', '{}'], ['1', '1.0'], ['1', '"1"']] as [$a, $b]) {
            self::assertNotSame(E3Observation::canonical($value($a)), E3Observation::canonical($value($b)), "$a versus $b");
        }
        self::assertSame(
            E3Observation::canonical($value('{"b":[],"a":{"x":null}}')),
            E3Observation::canonical($value('{"a":{"x":null},"b":[]}')),
        );
        self::assertSame('{}', json_encode($value('{}'), JSON_THROW_ON_ERROR));
        self::assertSame('[]', json_encode($value('[]'), JSON_THROW_ON_ERROR));
        self::assertSame('1.0', json_encode($value('1.0'), JSON_THROW_ON_ERROR | JSON_PRESERVE_ZERO_FRACTION));
    }

    public function test_failures_are_not_default_rejections(): void
    {
        $cases = [
            [200, '{"errors":null}', 'malformed_errors'],
            [200, '{"errors":[]}', 'malformed_errors'],
            [200, '{"errors":"failure"}', 'malformed_errors'],
            [200, '{"errors":{"message":"failure"}}', 'malformed_errors'],
            [200, '{"errors":[[]]}', 'malformed_errors'],
            [200, '{"errors":[{"message":null}]}', 'malformed_errors'],
            [200, '{"errors":[{"message":"x","extensions":[]}]}', 'malformed_errors'],
            [200, '{"errors":[{"message":"x","path":[-1]}]}', 'malformed_errors'],
            [200, '{"errors":[{"message":"x","locations":[{"line":0,"column":1}]}]}', 'malformed_errors'],
            [200, '{"data":[],"errors":[{"message":"x"}]}', 'malformed_graphql_data'],
            [200, '{"errors":[{"message":"x"}],"extensions":[]}', 'malformed_graphql_envelope'],
            [200, '<html>failure</html>', 'malformed_json'],
            [200, '', 'malformed_json'],
            [200, '{"message":"not GraphQL"}', 'non_graphql_payload'],
            [200, '[]', 'non_graphql_payload'],
            [200, '{}', 'non_graphql_payload'],
            [503, '<html>unavailable</html>', 'server_failure'],
            [400, '{"errors":[{"message":"Invalid request"}]}', 'transport_failure'],
            [200, '{"data":{"save":null},"errors":[{"message":"hidden","path":["save"],"extensions":{"code":"INTERNAL_SERVER_ERROR"}}]}', 'graphql_execution_error'],
            [200, '{"data":{"save":{"id":"11"}},"errors":[{"message":"hidden","path":["save","label"]}]}', 'partial_data_failure'],
            [200, '{"errors":[{"message":"Invalid request","locations":[{"line":1,"column":1}]}]}', 'graphql_rejection'],
            [200, '{"data":null,"errors":[{"message":"Invalid request"}]}', 'graphql_rejection'],
            [200, '{"data":null}', 'missing_success_data'],
        ];
        foreach ($cases as [$status, $json, $expected]) {
            $observation = self::capture($status, $json);
            $classification = E3Observation::classify($observation);
            self::assertSame($expected, $classification['kind'], $json);
            self::assertFalse($classification['successful_envelope'], $json);
            self::assertFalse($classification['default_rejection'], $json);
        }
        $valid = E3Observation::classify(self::capture(200, '{"errors":[{"message":"Invalid request"}]}'));
        self::assertTrue($valid['requires_attribution']);
        self::assertTrue($valid['rows_unchanged']);
    }

    public function test_every_success_requires_present_label_and_deleted_at_even_when_null(): void
    {
        $body = json_decode('{"data":{"save":{"id":"11","title":"written","label":null,"deleted_at":null}}}', flags: JSON_THROW_ON_ERROR);
        self::assertSame('success', E3Observation::classify(self::capture(200, json_encode($body, JSON_THROW_ON_ERROR)))['kind']);
        foreach (['label', 'deleted_at'] as $field) {
            $missing = json_decode(json_encode($body, JSON_THROW_ON_ERROR), flags: JSON_THROW_ON_ERROR);
            unset($missing->data->save->{$field});
            self::assertSame('missing_success_fields', E3Observation::classify(self::capture(200, json_encode($missing, JSON_THROW_ON_ERROR)))['kind']);
        }
        $body->data->save->label = [];
        self::assertSame('malformed_success_data', E3Observation::classify(self::capture(200, json_encode($body, JSON_THROW_ON_ERROR)))['kind']);
    }

    public function test_raw_capture_and_error_evidence_do_not_imply_rollback(): void
    {
        $invalid = E3Observation::capture(500, [255], [], []);
        self::assertSame([255], $invalid->body_bytes);
        self::assertNotNull($invalid->decode_error);
        self::assertSame('server_failure', E3Observation::classify($invalid)['kind']);
        $error = self::capture(200, '{"errors":[{"message":"Rejected"}]}');
        $error->after = [(object) ['id' => 77, 'label' => 'committed']];
        $classification = E3Observation::classify($error);
        self::assertSame('graphql_rejection', $classification['envelope']);
        self::assertFalse($classification['rows_unchanged']);
        self::assertFalse($classification['successful_envelope']);
        self::assertFalse($classification['default_rejection']);
    }

    private static function capture(int $status, string $body): \stdClass
    {
        return E3Observation::capture($status, array_values(unpack('C*', $body)), [], []);
    }
}
