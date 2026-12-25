<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Database\Eloquent\Builder;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\HasMany;
use Illuminate\Database\Eloquent\SoftDeletes;
use Laravel\Scout\Searchable;

final class Note extends Model
{
    use Searchable;
    use SoftDeletes;

    public $timestamps = false;

    public function toSearchableArray(): array
    {
        return ['title' => $this->title];
    }

    public function comments(): HasMany
    {
        return $this->hasMany(Comment::class);
    }

    public function scopeTagged(Builder $query, ?string $label): Builder
    {
        return $query->where('label', '=', $label);
    }
}
