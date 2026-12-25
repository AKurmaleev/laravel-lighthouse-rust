<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\MorphToMany;

final class Link extends Model
{
    public $timestamps = false;

    public function notes(): MorphToMany
    {
        return $this->morphedByMany(Note::class, 'linkable');
    }
}
