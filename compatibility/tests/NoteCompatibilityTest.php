<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Support\Facades\DB;
use LogicException;
use Nuwave\Lighthouse\GlobalId\GlobalIdServiceProvider;
use Nuwave\Lighthouse\LighthouseServiceProvider;
use Nuwave\Lighthouse\OrderBy\OrderByServiceProvider;
use Nuwave\Lighthouse\SoftDeletes\SoftDeletesServiceProvider;
use Nuwave\Lighthouse\Testing\MakesGraphQLRequests;
use Orchestra\Testbench\TestCase;
use PHPUnit\Framework\Attributes\DataProviderExternal;
use PHPUnit\Framework\Attributes\TestDox;
use RuntimeException;
use stdClass;

final class NoteCompatibilityTest extends TestCase
{
    use MakesGraphQLRequests;

    protected $loadEnvironmentVariables = false;

    /** @var array<string, stdClass> */
    private static array $rustResults;

    public static function setUpBeforeClass(): void
    {
        parent::setUpBeforeClass();

        $mutationCases = MutationCases::all();
        $filterCases = FilterCases::all();
        $collisions = array_intersect_key($mutationCases, $filterCases);

        if ($collisions !== []) {
            throw new LogicException('Duplicate compatibility case names: '.implode(', ', array_keys($collisions)));
        }

        $requests = array_map(static fn (array $case): array => $case['request'], $mutationCases + $filterCases);
        self::$rustResults = RustRunner::run($requests);
    }

    protected function getPackageProviders($app): array
    {
        return [
            LighthouseServiceProvider::class,
            GlobalIdServiceProvider::class,
            OrderByServiceProvider::class,
            SoftDeletesServiceProvider::class,
        ];
    }

    protected function defineEnvironment($app): void
    {
        $app['config']->set([
            'database.default' => 'sqlite',
            'database.connections.sqlite' => ['driver' => 'sqlite', 'database' => ':memory:'],
            'lighthouse.schema_path' => __DIR__.'/../schema.graphql',
            'lighthouse.schema_cache.enable' => false,
            'lighthouse.query_cache.enable' => false,
            'lighthouse.validation_cache.enable' => false,
            'lighthouse.namespaces.models' => [__NAMESPACE__],
        ]);
    }

    #[DataProviderExternal(MutationCases::class, 'all')]
    #[TestDox('$_dataName')]
    public function test_mutation(
        array $request,
        array $ids,
        array $deleted,
        ?array $rustDeleted = null,
        ?string $rustError = null,
    ): void {
        if ($rustDeleted !== null && $rustError !== null) {
            throw new LogicException('A mutation case cannot expect both Rust deleted IDs and a Rust error.');
        }

        [$php, $rust] = $this->runCase($request);

        NoteAssertions::assertMutation('PHP', $php, $ids, $deleted);

        if ($rustError !== null) {
            NoteAssertions::assertRejectedMutation('Rust', $rust, $rustError);

            return;
        }

        NoteAssertions::assertMutation('Rust', $rust, $ids, $rustDeleted ?? $deleted);
    }

    /**
     * @param  array{query: string, variables: array}  $request
     * @param  list<array{id: string, label: ?string}>  $notes
     */
    #[DataProviderExternal(FilterCases::class, 'all')]
    #[TestDox('$_dataName')]
    public function test_filter(array $request, array $notes): void
    {
        [$php, $rust] = $this->runCase($request);

        NoteAssertions::assertFilter('PHP', $php, $notes);
        NoteAssertions::assertFilter('Rust', $rust, $notes);
    }

    /**
     * @param  array{query: string, variables: array}  $request
     * @return array{0: stdClass, 1: stdClass}
     */
    private function runCase(array $request): array
    {
        $php = $this->runPhp($request['query'], $request['variables']);
        $rust = self::$rustResults[$this->dataName()];

        NoteAssertions::assertSameRows($php->before, $rust->before, 'PHP and Rust started with different rows.');

        return [$php, $rust];
    }

    private function runPhp(string $query, array $variables): stdClass
    {
        $sql = file_get_contents(__DIR__.'/../notes.sql') ?: throw new RuntimeException('Cannot read notes.sql.');
        DB::unprepared($sql);

        // Query the table directly so soft-deleted notes stay visible.
        $notes = DB::table('notes')->orderBy('id');
        $before = $notes->get()->all();
        $response = $this->graphQL($query, $variables);

        return (object) [
            'status' => $response->getStatusCode(),
            'body' => json_decode($response->getContent(), flags: JSON_THROW_ON_ERROR),
            'before' => $before,
            'after' => $notes->get()->all(),
        ];
    }
}
