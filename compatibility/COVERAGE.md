# Directive coverage

The [SQLite suite](README.md) compares Rust with PHP Lighthouse 6.79.0.
Its requests reach **69 of 92 directive names (75.0%)** in Rust's
[`SUPPORTED` registry](../src/schema/directives.rs). Name coverage alone
cannot establish parity. For example, the suite exercises `@aggregate` only
with model-level `SUM`.

To update the table, follow aliases and pagination wrappers in the comparison
requests back to the [schema](schema.graphql). Count each directive on a selected
field or a referenced argument once across the suite, even if a request omits
the variable value or has different expected results for PHP and Rust.

| Area | In comparison requests | Absent from comparison requests |
| --- | --- | --- |
| Model reads and pagination | `@all`, `@find`, `@first`, `@paginate`, `@count`, `@aggregate` | none |
| Filters | `@eq`, `@neq`, `@in`, `@notIn`, `@where`, `@whereBetween`, `@whereNotBetween`, `@whereNull`, `@whereNotNull`, `@whereKey`, `@whereJsonContains`, `@like`, `@whereConditions`, `@whereHasConditions` | none |
| Search, ordering and limits | `@search`, `@orderBy`, `@limit` | none |
| Scopes and builders | `@scope`, `@softDeletes`, `@trashed`, `@withoutGlobalScopes`, `@builder` | none |
| Relations | `@hasMany`, `@belongsTo`, `@hasOne`, `@belongsToMany`, `@hasOneThrough`, `@hasManyThrough`, `@morphOne`, `@morphMany`, `@morphTo`, `@morphToMany`, `@morphedByMany` | none |
| Loading and counts | `@lazyLoad`, `@with`, `@withCount` | none |
| Mutations | `@create`, `@createMany`, `@update`, `@updateMany`, `@upsert`, `@upsertMany`, `@delete`, `@forceDelete`, `@restore`, `@nest` | none |
| Field resolution | `@field`, `@rename` | `@method` |
| Inputs and validation | `@spread`, `@rules`, `@rulesForArray`, `@inject`, `@drop`, `@trim`, `@convertEmptyStringsToNull` | `@validator`, `@hash` |
| Authentication and access | `@auth`, `@guard`, `@can`, `@canFind`, `@canModel`, `@canQuery`, `@canResolved`, `@whereAuth` | `@canRoot`, `@throttle` |
| Schema, types and global IDs | none | `@model`, `@enum`, `@scalar`, `@deprecated`, `@show`, `@hide`, `@interface`, `@union`, `@node`, `@globalId`, `@namespaced` |
| Caching and query cost | none | `@complexity`, `@cache`, `@cacheKey`, `@clearCache`, `@cacheControl` |
| Uploads and events | none | `@upload`, `@event` |

## Comparison cases

Each named case from the [data providers](tests/NoteCompatibilityTest.php)
counts as one comparison. Of **532 comparisons**, 467 use the same expectations
for PHP and Rust. The other 65 track [known differences](README.md#what-the-tests-check):

| Group | Comparisons | Known differences |
| --- | --- | --- |
| Note queries and mutations | 327 | 14 |
| Writes | 37 | 9 |
| Nested writes | 83 | 29 |
| Relation reads | 5 | 0 |
| Inputs | 25 | 3 |
| Variables | 29 | 8 |
| Access | 26 | 2 |

The 14 differences in note requests are in six limited writes, two mutations with
omitted IDs, four `@spread` defaults and two filters with explicit `null`.

The [22 assertion helper tests](tests/NoteAssertionsTest.php) are excluded
from the comparison count.
