<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\Relations\BelongsTo;

final class Profile extends Model
{
    public $timestamps = false;

    public function writer(): BelongsTo
    {
        return $this->belongsTo(Writer::class);
    }
}
