<!-- Copyright (c) 2026 Interchouette-ITC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Database

[Documentation home](README.md) · [Make commands](MAKE.md)

OpenTrading uses PostgreSQL. The Docker SQL image and desktop PostgreSQL
template use [`docker/init.sql`](../docker/init.sql) to create the initial
schema on a **new** database. Editing that file does not upgrade an existing
data volume. There is no migration system or automatic schema upgrade at API
startup. The current initialization SQL includes the watchlist and alert
`market_type` columns.

## Existing development data

An existing Docker volume or desktop database is left untouched; its schema
may differ from the current initialization SQL. A `seaql_migrations` table
from an older build is no longer used and is not deleted automatically.
Back up any data you want to keep before replacing a database. There is no
automated data-preserving upgrade: for a disposable database, deliberately
recreate it to apply the current schema; for data you need to retain, review
the schema differences and handle them manually on a backup first.

`make docker-clean-dev` and `make docker-clean-sql` delete their respective
volumes and all data in them. The separate SQL service uses an anonymous
volume, which `make docker-run` does not automatically reattach when recreating
its container. The desktop database is stored separately in the application's
user-data directory. Restarting a container or application alone does not
reinitialize a retained database. None of these commands is a backup.
