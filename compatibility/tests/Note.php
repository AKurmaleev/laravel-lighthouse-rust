<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Database\Eloquent\Builder;
use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\BelongsToMany;
use Illuminate\Database\Eloquent\Relations\HasMany;
use Illuminate\Database\Eloquent\Relations\HasManyThrough;
use Illuminate\Database\Eloquent\Relations\MorphMany;
use Illuminate\Database\Eloquent\Relations\MorphToMany;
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

    public function getMorphClass(): string
    {
        return 'note';
    }

    public function reviews(): MorphMany
    {
        return $this->morphMany(Review::class, 'reviewable');
    }

    public function replies(): HasManyThrough
    {
        return $this->hasManyThrough(Reply::class, Comment::class);
    }

    public function bookmarks(): BelongsToMany
    {
        return $this->belongsToMany(Link::class)->withPivot('caption');
    }

    public function links(): MorphToMany
    {
        return $this->morphToMany(Link::class, 'linkable');
    }

    public function scopeTagged(Builder $query, ?string $label): Builder
    {
        return $query->where('label', '=', $label);
    }
}
