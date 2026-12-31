<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Database\Eloquent\Relations\Relation;
use Illuminate\Support\Facades\DB;
use Illuminate\Support\Facades\Gate;
use Laravel\Scout\ScoutServiceProvider;
use LogicException;
use Nuwave\Lighthouse\Auth\AuthServiceProvider as LighthouseAuthServiceProvider;
use Nuwave\Lighthouse\Validation\ValidationServiceProvider;
use Nuwave\Lighthouse\GlobalId\GlobalIdServiceProvider;
use Nuwave\Lighthouse\LighthouseServiceProvider;
use Nuwave\Lighthouse\OrderBy\OrderByServiceProvider;
use Nuwave\Lighthouse\Pagination\PaginationServiceProvider;
use Nuwave\Lighthouse\Scout\ScoutServiceProvider as LighthouseScoutServiceProvider;
use Nuwave\Lighthouse\SoftDeletes\SoftDeletesServiceProvider;
use Nuwave\Lighthouse\Testing\MakesGraphQLRequests;
use Nuwave\Lighthouse\WhereConditions\WhereConditionsServiceProvider;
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

        $requests = [];
        $providers = [
            MutationCases::softDeletesAndRestores(),
            MutationCases::forceDeletes(),
            MutationCases::spreadForceDeletes(),
            FilterCases::all(),
            ModelReadCases::all(),
            PaginationCases::all(),
            RelationPaginationCases::all(),
            WriteCases::all(),
            NestedWriteCases::all(),
            RelationReadCases::all(),
            InputCases::all(),
            VariableCases::all(),
            DocumentValidationCases::all(),
            AccessCases::all(),
        ];

        foreach ($providers as $cases) {
            foreach ($cases as $name => $case) {
                if (isset($requests[$name])) {
                    throw new LogicException("Duplicate compatibility case name: $name");
                }

                $requests[$name] = $case['request'];
            }
        }

        self::$rustResults = RustRunner::run($requests);
    }

    protected function getPackageProviders($app): array
    {
        return [
            LighthouseServiceProvider::class,
            LighthouseAuthServiceProvider::class,
            ValidationServiceProvider::class,
            GlobalIdServiceProvider::class,
            OrderByServiceProvider::class,
            PaginationServiceProvider::class,
            ScoutServiceProvider::class,
            LighthouseScoutServiceProvider::class,
            SoftDeletesServiceProvider::class,
            WhereConditionsServiceProvider::class,
        ];
    }

    protected function setUp(): void
    {
        parent::setUp();

        Relation::morphMap(['writer' => Writer::class, 'article' => Article::class]);
        Gate::policy(Article::class, ArticlePolicy::class);
        Gate::define('admin', static fn (User $user): bool => $user->id === 1);
    }

    protected function defineEnvironment($app): void
    {
        $app['config']->set([
            'database.default' => 'sqlite',
            'database.connections.sqlite' => ['driver' => 'sqlite', 'database' => ':memory:'],
            'scout.driver' => 'database',
            'lighthouse.schema_path' => __DIR__.'/../schema.graphql',
            'lighthouse.schema_cache.enable' => false,
            'lighthouse.query_cache.enable' => false,
            'lighthouse.validation_cache.enable' => false,
            'lighthouse.namespaces.models' => [__NAMESPACE__],
            'lighthouse.namespaces.queries' => __NAMESPACE__,
        ]);
    }

    /**
     * @param  array{query: string, variables: array}  $request
     * @param  array<string, mixed>  $data
     */
    #[DataProviderExternal(ModelReadCases::class, 'all')]
    #[DataProviderExternal(PaginationCases::class, 'all')]
    #[TestDox('$_dataName')]
    public function test_model_read(array $request, array $data, ?string $error = null): void
    {
        [$php, $rust] = $this->runCase($request);

        NoteAssertions::assertRead('PHP', $php, $data, $error);
        NoteAssertions::assertRead('Rust', $rust, $data, $error);
    }

    /**
     * @param  array{query: string, variables: array}  $request
     * @param  array<string, mixed>  $data
     * @param  list<string|int>|null  $errorPath
     */
    #[DataProviderExternal(RelationPaginationCases::class, 'all')]
    #[TestDox('$_dataName')]
    public function test_model_read_paginated_relation(
        array $request,
        array $data,
        ?string $error = null,
        ?array $errorPath = null,
    ): void {
        [$php, $rust] = $this->runCase($request);

        NoteAssertions::assertRead('PHP', $php, $data, $error, $errorPath);
        NoteAssertions::assertRead('Rust', $rust, $data, $error, $errorPath);
    }

    /**
     * @param  array{query: string, variables: array, operationName?: string, user?: int}  $request
     * @param  array<string, mixed>  $expected
     * @param  array<string, mixed>|null  $rust
     */
    #[DataProviderExternal(WriteCases::class, 'all')]
    #[DataProviderExternal(NestedWriteCases::class, 'all')]
    #[DataProviderExternal(RelationReadCases::class, 'all')]
    #[DataProviderExternal(InputCases::class, 'all')]
    #[DataProviderExternal(VariableCases::class, 'all')]
    #[DataProviderExternal(DocumentValidationCases::class, 'all')]
    #[DataProviderExternal(AccessCases::class, 'all')]
    #[TestDox('$_dataName')]
    public function test_library(array $request, array $expected, ?array $rust = null): void
    {
        [$phpResult, $rustResult] = $this->runCase($request);

        NoteAssertions::assertSameTables($phpResult->tables_before, $rustResult->tables_before);
        NoteAssertions::assertLibrary('PHP', $phpResult, $expected);
        NoteAssertions::assertLibrary('Rust', $rustResult, $rust ?? $expected);
    }

    #[DataProviderExternal(MutationCases::class, 'softDeletesAndRestores')]
    #[TestDox('$_dataName')]
    public function test_mutation(
        array $request,
        array $ids,
        array $deleted,
        ?array $rustDeleted = null,
        ?string $rustError = null,
        ?array $rustIds = null,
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

        NoteAssertions::assertMutation('Rust', $rust, $rustIds ?? $ids, $rustDeleted ?? $deleted);
    }

    #[DataProviderExternal(MutationCases::class, 'forceDeletes')]
    #[DataProviderExternal(MutationCases::class, 'spreadForceDeletes')]
    #[TestDox('$_dataName')]
    public function test_force_delete(
        array $request,
        array $ids,
        array $removed,
        ?array $rustRemoved = null,
        ?array $rustIds = null,
    ): void {
        [$php, $rust] = $this->runCase($request);

        NoteAssertions::assertForceDelete('PHP', $php, $ids, $removed);
        NoteAssertions::assertForceDelete('Rust', $rust, $rustIds ?? $ids, $rustRemoved ?? $removed);
    }

    /**
     * @param  array{query: string, variables: array}  $request
     * @param  list<array{
     *     id: string,
     *     label: ?string,
     *     comments?: list<array{id: string}>,
     *     preloadedComments?: list<array{noteId: string}>,
     * }>  $notes
     * @param  list<array{id: string, label: ?string}>|null  $rustNotes
     */
    #[DataProviderExternal(FilterCases::class, 'all')]
    #[TestDox('$_dataName')]
    public function test_filter(
        array $request,
        array $notes,
        ?array $rustNotes = null,
        ?string $phpError = null,
    ): void {
        [$php, $rust] = $this->runCase($request);

        NoteAssertions::assertFilter('PHP', $php, $notes, $phpError);
        NoteAssertions::assertFilter('Rust', $rust, $rustNotes ?? $notes);
    }

    /**
     * @param  array{query: string, variables: array, operationName?: string, user?: int}  $request
     * @return array{0: stdClass, 1: stdClass}
     */
    private function runCase(array $request): array
    {
        $this->seedRows();

        if (isset($request['user'])) {
            $this->actingAs(User::query()->findOrFail($request['user']));
        }

        $php = $this->runPhp($request['query'], $request['variables'], $request['operationName'] ?? null);
        $rust = self::$rustResults[$this->dataName()];

        NoteAssertions::assertSameRows($php->before, $rust->before, 'PHP and Rust started with different rows.');

        return [$php, $rust];
    }

    private function runPhp(string $query, array $variables, ?string $operationName = null): stdClass
    {
        // Query the table directly so soft-deleted notes stay visible.
        $notes = DB::table('notes')->orderBy('id');
        $before = $notes->get()->all();
        $tablesBefore = $this->tables();
        $request = ['query' => $query, 'variables' => (object) $variables];
        if ($operationName !== null) {
            $request['operationName'] = $operationName;
        }
        $response = $this->postGraphQL($request);

        return (object) [
            'status' => $response->getStatusCode(),
            'body' => json_decode($response->getContent(), flags: JSON_THROW_ON_ERROR),
            'before' => $before,
            'after' => $notes->get()->all(),
            'tables_before' => $tablesBefore,
            'tables_after' => $this->tables(),
        ];
    }

    private function seedRows(): void
    {
        $sql = file_get_contents(__DIR__.'/../notes.sql') ?: throw new RuntimeException('Cannot read notes.sql.');
        DB::unprepared($sql);
    }

    private function tables(): stdClass
    {
        $sql = file_get_contents(__DIR__.'/../snapshot.sql') ?: throw new RuntimeException('Cannot read snapshot.sql.');

        return json_decode(DB::selectOne($sql)->tables, flags: JSON_THROW_ON_ERROR);
    }
}
