<?php declare(strict_types=1);

namespace Compatibility;

/** Users may see published or own articles, change only their own, and only user 1 may create. */
final class ArticlePolicy
{
    public function view(?User $user, ?Article $article = null): bool
    {
        return $article !== null
            && ($article->status === 'published' || ($user !== null && (int) $article->writer_id === $user->id));
    }

    public function update(User $user, Article $article): bool
    {
        return (int) $article->writer_id === $user->id;
    }

    public function create(User $user): bool
    {
        return $user->id === 1;
    }
}
