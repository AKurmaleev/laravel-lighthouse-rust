<?php declare(strict_types=1);

namespace Compatibility;

use InvalidArgumentException;
use stdClass;
use Symfony\Component\Process\Process;
use UnexpectedValueException;

final class RustRunner
{
    /**
     * @param  array<string, array{query: string, variables: array, operationName?: string, user?: int}>  $requests
     * @return array<string, stdClass>
     */
    public static function run(array $requests): array
    {
        if ($requests === []) {
            throw new InvalidArgumentException('No GraphQL requests to compare.');
        }

        $batch = [];

        foreach ($requests as $id => $request) {
            $batch[] = [
                'id' => $id,
                'query' => $request['query'],
                'operationName' => $request['operationName'] ?? null,
                // Encode an empty variable map as {} while keeping list values such as ids: [].
                'variables' => (object) $request['variables'],
                'user' => $request['user'] ?? null,
            ];
        }

        $process = new Process(['cargo', 'run', '--quiet', '--locked'], dirname(__DIR__));
        $process->setTimeout(240);
        $process->setInput(json_encode($batch, JSON_THROW_ON_ERROR));
        $process->mustRun();

        $results = json_decode($process->getOutput(), flags: JSON_THROW_ON_ERROR);

        if (! is_array($results)) {
            throw new UnexpectedValueException('Expected a list of results from Rust.');
        }

        $byId = [];

        foreach ($results as $result) {
            $id = $result->id ?? null;

            if (! is_string($id) || ! isset($requests[$id])) {
                throw new UnexpectedValueException('Unexpected Rust case ID: '.json_encode($id));
            }

            if (isset($byId[$id])) {
                throw new UnexpectedValueException("Duplicate Rust result for $id.");
            }

            $byId[$id] = $result;
        }

        $missing = array_diff_key($requests, $byId);

        if ($missing !== []) {
            throw new UnexpectedValueException('Missing Rust results for '.implode(', ', array_keys($missing)).'.');
        }

        return $byId;
    }
}
