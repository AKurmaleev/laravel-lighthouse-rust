<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\BelongsTo;
use Illuminate\Database\Eloquent\Relations\BelongsToMany;
use Illuminate\Database\Eloquent\Relations\MorphMany;

final class Article extends Model
{
    public $timestamps = false;

    public function writer(): BelongsTo
    {
        return $this->belongsTo(Writer::class);
    }

    public function owner(): BelongsTo
    {
        return $this->belongsTo(User::class, 'writer_id');
    }

    public function topics(): BelongsToMany
    {
        return $this->belongsToMany(Topic::class)->withPivot('weight');
    }

    public function images(): MorphMany
    {
        return $this->morphMany(Image::class, 'imageable');
    }
}
