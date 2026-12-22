<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\SoftDeletes;

final class Note extends Model
{
    use SoftDeletes;

    public $timestamps = false;
}
