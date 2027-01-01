"""Shared, conservative preflight checks for ordered schema migrations."""

VERSION_ORDER = {
    version: index
    for index, version in enumerate(
        ("0.9.0", "0.10.0", "0.11.0", "0.12.0", "0.13.0", "0.14.0", "0.15.0")
    )
}


class MigrationError(Exception):
    """A preflight error with a localizable message key and placeholders."""

    def __init__(self, key, **values):
        self.key = key
        self.values = values
        super().__init__(key)


def quote_identifier(name):
    return '"' + name.replace('"', '""') + '"'


def object_types(conn):
    return {
        row[0]: row[1]
        for row in conn.execute(
            "SELECT name, type FROM sqlite_master WHERE name NOT LIKE 'sqlite_%'"
        )
    }


def schema_versions(conn, objects):
    if objects.get("schema_version") != "table":
        return set()
    return {
        row[0]
        for row in conn.execute("SELECT version FROM schema_version")
    }


def found_versions(versions):
    return ", ".join(sorted(versions)) or "aucune"


def preflight(conn, source_version, target_version, required_columns=None,
              forbidden_objects=()):
    """Refuse unknown, already migrated, or structurally incompatible sources.

    source_version=None denotes a legacy v0.8.x database without schema_version.
    No writes are performed by this function.
    """
    required_columns = required_columns or {}
    objects = object_types(conn)
    versions = schema_versions(conn, objects)

    if source_version is None:
        if "schema_version" in objects:
            raise MigrationError(
                "migrate_common.bad_version",
                expected="0.8.x sans schema_version",
                found=found_versions(versions),
            )
    else:
        if objects.get("schema_version") != "table":
            raise MigrationError(
                "migrate_common.missing_tables", tables="schema_version"
            )
        unknown = sorted(versions - set(VERSION_ORDER))
        if unknown or source_version not in versions:
            raise MigrationError(
                "migrate_common.bad_version",
                expected=source_version,
                found=found_versions(versions),
            )
        later = sorted(
            (version for version in versions
             if VERSION_ORDER[version] >= VERSION_ORDER[target_version]),
            key=VERSION_ORDER.__getitem__,
        )
        if later:
            raise MigrationError(
                "migrate_common.already",
                version=later[0], found=found_versions(versions),
            )

    missing_tables = sorted(
        table for table in required_columns
        if objects.get(table) != "table"
    )
    if missing_tables:
        raise MigrationError(
            "migrate_common.missing_tables", tables=", ".join(missing_tables)
        )
    for table, required in required_columns.items():
        columns = {
            row[1]
            for row in conn.execute(
                "PRAGMA table_info(" + quote_identifier(table) + ")"
            )
        }
        missing = sorted(set(required) - columns)
        if missing:
            raise MigrationError(
                "migrate_common.missing_columns",
                table=table, columns=", ".join(missing),
            )

    conflicts = [
        f"{name} ({objects[name]})"
        for name in forbidden_objects
        if name in objects
    ]
    if conflicts:
        raise MigrationError(
            "migrate_common.conflicts", objects=", ".join(conflicts)
        )
