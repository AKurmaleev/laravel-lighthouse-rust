<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Support\Facades\DB;
use Nuwave\Lighthouse\GlobalId\GlobalIdServiceProvider;
use Nuwave\Lighthouse\LighthouseServiceProvider;
use Nuwave\Lighthouse\OrderBy\OrderByServiceProvider;
use Nuwave\Lighthouse\SoftDeletes\SoftDeletesServiceProvider;
use Nuwave\Lighthouse\Testing\MakesGraphQLRequests;
use Nuwave\Lighthouse\Testing\UsesTestSchema;
use Orchestra\Testbench\TestCase;
use PHPUnit\Framework\AssertionFailedError;
use PHPUnit\Framework\Attributes\DataProvider;
use PHPUnit\Framework\Attributes\Group;
use RuntimeException;
use stdClass;
use Symfony\Component\Process\Process;

#[Group('lifecycle')]
final class CoverageE3LifecycleComparisonTest extends TestCase
{
    use MakesGraphQLRequests;
    use UsesTestSchema;

    protected $loadEnvironmentVariables = false;

    private static array $native;

    public static function setUpBeforeClass(): void
    {
        parent::setUpBeforeClass();
        // Execution owner supplies a prebuilt, qualified binary. Never build from PHPUnit.
        $configured = getenv('COVERAGE_E3_LIFECYCLE_NATIVE');
        $binary = is_string($configured) && $configured !== '' ? realpath($configured) : false;
        if ($binary === false || ! is_file($binary)) {
            throw new RuntimeException('COVERAGE_E3_LIFECYCLE_NATIVE must name the qualified lifecycle executable.');
        }
        $process = new Process([$binary], dirname(__DIR__));
        $process->setTimeout(240);
        $process->mustRun();
        $results = json_decode($process->getOutput(), flags: JSON_THROW_ON_ERROR);
        self::record('NATIVE_BATCH', ['exit' => $process->getExitCode(), 'observations' => $results]);
        if (! is_array($results) || ! array_is_list($results)) {
            throw new RuntimeException('Native lifecycle observations must be a list.');
        }
        $cases = CoverageE3LifecycleCases::all();
        self::$native = [];
        foreach ($results as $result) {
            if (! ($result instanceof stdClass) || ! isset($result->id) || ! is_string($result->id)
                || ! isset($cases[$result->id]) || isset(self::$native[$result->id])
                || ! isset($result->steps) || ! is_array($result->steps) || ! array_is_list($result->steps)
                || count($result->steps) !== count($cases[$result->id])) {
                throw new RuntimeException('Malformed, unexpected, duplicate or incomplete lifecycle scenario.');
            }
            $expectedFixture = array_map(static fn (array $step): stdClass => (object) [
                'field' => $step['field'], 'ids' => $step['ids'], 'label' => $step['label'],
                'returned' => $step['native_ids'], 'deleted' => $step['deleted'], 'removed' => $step['removed'],
            ], $cases[$result->id]);
            if (! isset($result->fixture) || E3Observation::canonical($result->fixture) !== E3Observation::canonical($expectedFixture)) {
                throw new RuntimeException('Native/PHP authored fixture specifications diverged.');
            }
            self::$native[$result->id] = $result->steps;
        }
        if (array_keys(self::$native) !== array_keys($cases)) {
            throw new RuntimeException('Native lifecycle scenario identity/order mismatch.');
        }
    }

    protected function getPackageProviders($app): array
    {
        return [LighthouseServiceProvider::class, GlobalIdServiceProvider::class, SoftDeletesServiceProvider::class, OrderByServiceProvider::class];
    }

    protected function defineEnvironment($app): void
    {
        $app['config']->set([
            'app.debug' => false,
            'database.default' => 'sqlite',
            'database.connections.sqlite' => ['driver' => 'sqlite', 'database' => ':memory:'],
            'lighthouse.schema_cache.enable' => false,
            'lighthouse.query_cache.enable' => false,
            'lighthouse.validation_cache.enable' => false,
            'lighthouse.namespaces.models' => [__NAMESPACE__],
        ]);
    }

    protected function setUp(): void
    {
        parent::setUp();
        $this->schema = CoverageE3LifecycleCases::SCHEMA;
        $this->setUpTestSchema();
    }

    public static function scenarios(): iterable
    {
        foreach (CoverageE3LifecycleCases::all() as $name => $steps) {
            yield $name => [$steps];
        }
    }

    #[DataProvider('scenarios')]
    public function test_lifecycle_rows_and_returned_selection(array $steps): void
    {
        $sql = file_get_contents(__DIR__.'/../e3-defaults/seed.sql');
        if ($sql === false) { throw new RuntimeException('Cannot read frozen lifecycle seed.'); }
        DB::unprepared($sql);
        $policy = [
            'force_fill' => $this->app['config']->get('lighthouse.force_fill'),
            'transactional_mutations' => $this->app['config']->get('lighthouse.transactional_mutations'),
        ];
        self::assertSame(['force_fill' => true, 'transactional_mutations' => true], $policy);
        $failures = [];
        $previous = [];
        foreach ($steps as $index => $step) {
            $query = CoverageE3LifecycleCases::query($step);
            $before = self::snapshot();
            $response = $this->postGraphQL(['query' => $query, 'variables' => (object) []]);
            $php = E3Observation::capture($response->getStatusCode(), array_values(unpack('C*', $response->getContent())), $before, self::snapshot());
            $raw = self::$native[$this->dataName()][$index];
            if (! ($raw instanceof stdClass) || ! isset($raw->query, $raw->status, $raw->body_bytes, $raw->before, $raw->after)
                || ! is_int($raw->status) || ! is_array($raw->body_bytes) || ! is_array($raw->before) || ! is_array($raw->after)) {
                throw new RuntimeException('Malformed native lifecycle step.');
            }
            $native = E3Observation::capture($raw->status, $raw->body_bytes, $raw->before, $raw->after);
            self::record('PAIR', [
                'id' => $this->dataName(), 'step' => $index, 'query' => $query, 'native_query' => $raw->query,
                'policy' => $policy, 'expected' => $step,
                'php_delta' => self::delta($php), 'native_delta' => self::delta($native),
                'php' => $php, 'native' => $native,
            ]);
            self::assertSame($query, $raw->query, 'Paired request identity drifted');
            foreach (['php' => $php, 'native' => $native] as $side => $observation) {
                try {
                    if ($index === 0) {
                        self::assertRows($observation->before, [33], []);
                        self::assertSame("2025-03-01 09:00:00", $observation->before[2]->deleted_at);
                    }
                    else { self::assertSame(E3Observation::canonical($previous[$side]), E3Observation::canonical($observation->before), 'Scenario reset between steps'); }
                    self::assertObservation($side, $step, $observation);
                } catch (AssertionFailedError $error) {
                    $failures[] = $side.' step '.$index.': '.$error->getMessage();
                }
                $previous[$side] = $observation->after;
            }
        }
        self::assertSame([], $failures, 'Lifecycle side-specific failures; all paired steps retained');
    }

    private static function assertObservation(string $side, array $step, stdClass $observation): void
    {
        self::assertSame(200, $observation->status);
        self::assertNull($observation->decode_error);
        // Reuse only generic capture/canonical helpers, not the frozen save-object classifier.
        self::assertInstanceOf(stdClass::class, $observation->body);
        self::assertFalse(property_exists($observation->body, 'errors'), 'Unexpected GraphQL error');
        self::assertTrue(property_exists($observation->body, 'data'), 'Missing GraphQL data');
        self::assertSame([], array_values(array_diff(array_keys(get_object_vars($observation->body)), ['data', 'extensions'])));
        if (property_exists($observation->body, 'extensions')) { self::assertInstanceOf(stdClass::class, $observation->body->extensions); }
        self::assertRows($observation->after, $step['deleted'], $step['removed']);
        foreach ($observation->before as $before) {
            $after = array_values(array_filter($observation->after, static fn (stdClass $row): bool => $row->id === $before->id));
            if ($after !== [] && ($before->deleted_at === null) === ($after[0]->deleted_at === null)) {
                self::assertSame(E3Observation::canonical($before), E3Observation::canonical($after[0]), 'Unchanged lifecycle state must retain all bytes');
            }
        }
        self::assertInstanceOf(stdClass::class, $observation->body->data);
        self::assertSame(['notes'], array_keys(get_object_vars($observation->body->data)));
        $notes = $observation->body->data->notes;
        $ids = $step[$side.'_ids'];
        if (str_ends_with($step['field'], 'One')) {
            if ($ids === []) { self::assertNull($notes); $returned = []; }
            else { self::assertInstanceOf(stdClass::class, $notes); $returned = [$notes]; }
        } else {
            self::assertIsArray($notes);
            self::assertTrue(array_is_list($notes));
            $returned = $notes;
        }
        self::assertSame(array_map(strval(...), $ids), array_map(static fn (stdClass $row): mixed => $row->id, $returned));
        // A purge returns the removed preimage; delete/restore return the post-state.
        $persisted = str_starts_with($step['field'], 'purge') ? $observation->before : $observation->after;
        foreach ($returned as $row) {
            self::assertInstanceOf(stdClass::class, $row);
            self::assertSame(['id', 'title', 'label', 'deleted_at'], array_keys(get_object_vars($row)));
            $matches = array_values(array_filter($persisted, static fn (stdClass $state): bool => (string) $state->id === $row->id));
            self::assertCount(1, $matches);
            self::assertSame($matches[0]->title, $row->title);
            self::assertSame($matches[0]->label, $row->label);
            self::assertSame($matches[0]->deleted_at === null, $row->deleted_at === null);
            if ($row->deleted_at !== null) { self::assertIsString($row->deleted_at); self::assertNotSame('', $row->deleted_at); }
        }
    }

    private static function assertRows(array $rows, array $deleted, array $removed): void
    {
        self::assertTrue(array_is_list($rows));
        $seed = [11 => ['Existing target', 'existing-label'], 22 => ['Active sentinel', 'active-sentinel'], 33 => ['Deleted sentinel', 'deleted-sentinel']];
        $expectedIds = array_values(array_diff(array_keys($seed), $removed));
        self::assertSame($expectedIds, array_map(static fn (stdClass $row): mixed => $row->id, $rows));
        foreach ($rows as $row) {
            self::assertInstanceOf(stdClass::class, $row);
            self::assertSame(['id', 'title', 'label', 'deleted_at'], array_keys(get_object_vars($row)));
            self::assertIsInt($row->id);
            self::assertSame($seed[$row->id], [$row->title, $row->label]);
            self::assertSame(in_array($row->id, $deleted, true), $row->deleted_at !== null);
            if ($row->deleted_at !== null) { self::assertIsString($row->deleted_at); self::assertNotSame('', $row->deleted_at); }
        }
    }

    private static function snapshot(): array
    {
        return DB::table('default_notes')->orderBy('id')->get()->map(static fn ($row): stdClass => (object) [
            'id' => (int) $row->id, 'title' => $row->title, 'label' => $row->label, 'deleted_at' => $row->deleted_at,
        ])->all();
    }

    private static function delta(stdClass $observation): array
    {
        $before = []; $after = [];
        foreach ($observation->before as $row) { $before[$row->id] = $row; }
        foreach ($observation->after as $row) { $after[$row->id] = $row; }
        return [
            'removed' => array_keys(array_diff_key($before, $after)),
            'added' => array_keys(array_diff_key($after, $before)),
            'changed' => array_values(array_filter(array_keys(array_intersect_key($before, $after)), static fn (int $id): bool => E3Observation::canonical($before[$id]) !== E3Observation::canonical($after[$id]))),
        ];
    }

    private static function record(string $kind, array $record): void
    {
        $line = "\nCOVERAGE_E3_LIFECYCLE_".$kind.' '.json_encode($record, JSON_THROW_ON_ERROR | JSON_UNESCAPED_SLASHES)."\n";
        if (fwrite(STDOUT, $line) !== strlen($line)) { throw new RuntimeException('Incomplete lifecycle evidence output.'); }
    }
}
