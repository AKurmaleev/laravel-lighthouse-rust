<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\MorphTo;

final class Image extends Model
{
    public $timestamps = false;

    public function imageable(): MorphTo
    {
        return $this->morphTo();
    }
}
