<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Support\Facades\DB;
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

final class MutationCompatibilityTest extends TestCase
{
    use MakesGraphQLRequests;

    protected $loadEnvironmentVariables = false;

    /** @var array<string, stdClass> */
    private static array $rustResults;

    public static function setUpBeforeClass(): void
    {
        parent::setUpBeforeClass();

        $requests = array_map(static fn (array $case): array => $case['request'], MutationCases::all());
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
    ): void {
        $php = $this->runPhp($request['query'], $request['variables']);
        $rust = self::$rustResults[$this->dataName()];

        self::assertEquals($php->before, $rust->before, 'PHP and Rust started with different rows.');
        MutationAssertions::assertResult('PHP', $php, $ids, $deleted);
        MutationAssertions::assertResult('Rust', $rust, $ids, $rustDeleted ?? $deleted);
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
