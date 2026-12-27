<?php declare(strict_types=1);

namespace Compatibility;

use Illuminate\Foundation\Auth\User as Authenticatable;

final class User extends Authenticatable
{
    public $timestamps = false;
}
