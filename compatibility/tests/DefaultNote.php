<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Database\Eloquent\Model;
use Illuminate\Database\Eloquent\SoftDeletes;

final class DefaultNote extends Model
{
    use SoftDeletes;

    public $timestamps = false;

    protected $table = 'default_notes';

    protected $fillable = ['id', 'title', 'label'];
}
