<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Database\Eloquent\Collection;
use Nuwave\Lighthouse\Execution\ResolveInfo;
use Nuwave\Lighthouse\Support\Contracts\GraphQLContext;

final class NoteReport
{
    /**
     * @param  array<string, mixed>  $args
     * @return Collection<int, Note>
     */
    public function __invoke(mixed $root, array $args, GraphQLContext $context, ResolveInfo $resolveInfo): Collection
    {
        return $resolveInfo->enhanceBuilder(
            Note::query()->orderBy('id'),
            [],
            $root,
            $args,
            $context,
            $resolveInfo,
        )->get();
    }
}
