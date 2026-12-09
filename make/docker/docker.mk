# Copyright (c) 2026 Interchouette-ITC
# SPDX-License-Identifier: BUSL-1.1

docker-build-sql:
	docker build --network=host --build-arg APP_VERSION=$(APP_VERSION) -t open-trading-sql:local -f ./docker/Dockerfile-sql docker

docker-run-sql:
	$(COMPOSE_SQL) up

docker-stop-sql:
	$(COMPOSE_SQL) down

docker-clean-sql:
	$(COMPOSE_SQL) down -v
	@echo "SQL volume cleaned - next make docker-run-sql will apply docker/init.sql fresh"

docker-run-rest:
	$(COMPOSE_REST_HOST) up

docker-stop-rest:
	$(COMPOSE_REST_HOST) down

docker-wait-sql:
	@echo "Waiting for PostgreSQL (open-trading-sql)..."
	@attempts=0; until docker exec open-trading-sql pg_isready -U open_trading -d open_trading >/dev/null 2>&1; do \
		attempts=$$((attempts + 1)); \
		if [ "$$attempts" -ge 60 ]; then \
			echo "PostgreSQL was not ready after 60 seconds; inspect the open-trading-sql container logs." >&2; \
			exit 1; \
		fi; \
		sleep 1; \
	done

docker-run-log:
	$(COMPOSE_SQL) down 2>/dev/null || true
	$(COMPOSE_REST_HOST) down 2>/dev/null || true
	docker rm -f open-trading-sql open-trading-postgrest-dev 2>/dev/null || true
	$(COMPOSE_SQL) up -d --force-recreate
	$(MAKE) docker-wait-sql
	$(COMPOSE_REST_HOST) up --force-recreate

docker-run:
	$(COMPOSE_SQL) down 2>/dev/null || true
	$(COMPOSE_REST_HOST) down 2>/dev/null || true
	docker rm -f open-trading-sql open-trading-postgrest-dev 2>/dev/null || true
	$(COMPOSE_SQL) up -d --force-recreate
	$(MAKE) docker-wait-sql
	$(COMPOSE_REST_HOST) up -d --force-recreate

docker-stop:
	$(COMPOSE_REST_HOST) stop 2>/dev/null || true
	$(COMPOSE_SQL) stop 2>/dev/null || true

docker-build:
	docker build --network=host --build-arg APP_VERSION=$(APP_VERSION) -t $(APP_IMAGE):$(TAG) -f ./docker/Dockerfile .

docker-help:
	@echo "Docker tip targets (tag $(TIP_TAG), image $(IMAGE_NAME)):"
	@echo "  make docker-build-dev                 build tip for Hub + GHCR namespaces"
	@echo "  make docker-push-dev-hub              push tip to $(HUB_IMAGE)"
	@echo "  make docker-push-dev-ghcr-ot          push tip to $(GHCR_OT_IMAGE) (hosted demo)"
	@echo "  make docker-push-dev-ghcr-ot-worker   push tip to $(GHCR_OT_WORKER_IMAGE)"
	@echo "  make docker-push-dev-ghcr-itc-org     push tip to $(GHCR_ITC_ORG_IMAGE)"
	@echo "  make docker-push-dev-ghcr-personal    push tip to $(GHCR_PERSONAL_IMAGE)"
	@echo "  make docker-hub-desc                  sync Hub Overview from docker/DOCKERHUB.md"
	@echo "  make docker-build / docker-push       build / push REGISTRY/TAG (default $(APP_IMAGE):$(TAG))"

# Tip image: one build, tag every publish namespace.
docker-build-dev:
	docker build --network=host --build-arg APP_VERSION=$(APP_VERSION) \
		-t $(HUB_IMAGE):$(TIP_TAG) -f ./docker/Dockerfile .
	docker tag $(HUB_IMAGE):$(TIP_TAG) $(GHCR_OT_IMAGE):$(TIP_TAG)
	docker tag $(HUB_IMAGE):$(TIP_TAG) $(GHCR_OT_WORKER_IMAGE):$(TIP_TAG)
	docker tag $(HUB_IMAGE):$(TIP_TAG) $(GHCR_ITC_ORG_IMAGE):$(TIP_TAG)
	docker tag $(HUB_IMAGE):$(TIP_TAG) $(GHCR_PERSONAL_IMAGE):$(TIP_TAG)
	docker tag $(HUB_IMAGE):$(TIP_TAG) $(APP_IMAGE):$(TIP_TAG)

docker-push-dev-hub:
	docker push $(HUB_IMAGE):$(TIP_TAG)

docker-push-dev-ghcr-ot:
	docker push $(GHCR_OT_IMAGE):$(TIP_TAG)

docker-push-dev-ghcr-ot-worker:
	docker push $(GHCR_OT_WORKER_IMAGE):$(TIP_TAG)

docker-push-dev-ghcr-itc-org:
	docker push $(GHCR_ITC_ORG_IMAGE):$(TIP_TAG)

docker-push-dev-ghcr-personal:
	docker push $(GHCR_PERSONAL_IMAGE):$(TIP_TAG)

# Sync Hub Overview from docker/DOCKERHUB.md (needs DOCKER_* or docker login).
docker-hub-desc:
	python3 docker/sync-hub-description.py

docker-check-image:
	docker run --rm --network none --read-only --entrypoint sh $(APP_IMAGE):$(TAG) -c \
		'test -x /usr/local/bin/open-trading-api && test -x /usr/local/bin/open-trading-mcp && test -x /usr/local/bin/postgrest && test -f /app/nest/main.js && test -f /usr/share/nginx/html/index.html'

docker-smoke-image:
	bash make/docker/smoke-container.sh $(APP_IMAGE):$(TAG)

.PHONY: docker-help docker-check-image docker-smoke-image docker-build-dev \
	docker-push-dev-hub docker-push-dev-ghcr-ot docker-push-dev-ghcr-ot-worker \
	docker-push-dev-ghcr-itc-org docker-push-dev-ghcr-personal docker-hub-desc

docker-push:
	docker push $(APP_IMAGE):$(TAG)

docker-run-dev:
	@echo "Starting OpenTrading (foreground). UI: http://localhost:8080 — MCP: http://127.0.0.1:8181 (localhost only)"
	@echo "For background: make docker-run-dev-detached"
	$(COMPOSE_APP) up --build

docker-run-dev-detached:
	$(COMPOSE_APP) up -d --build --force-recreate
	@echo ""
	@echo "OpenTrading is running (dev ports)."
	@echo "  UI:          http://localhost:8080"
	@echo "  MCP HTTP:    http://127.0.0.1:8181 (localhost only)"
	@echo "  API health:  http://localhost:8080/api/health"
	@echo "  Rust health: http://localhost:8080/trading/health"
	@echo "  Stop:        make docker-stop-dev"

docker-stop-dev:
	$(COMPOSE_APP) down

docker-clean-dev:
	$(COMPOSE_APP) down -v
	@echo "Dev volume cleaned - next make docker-run-dev will apply docker/init.sql fresh"

docker-run-prod:
	APP_PORT=80 MCP_HTTP_PORT=81 $(COMPOSE_APP) up -d --build --force-recreate
	@echo "OpenTrading prod: http://localhost:80 — MCP: http://127.0.0.1:81 (localhost only)"

docker-stop-prod:
	$(COMPOSE_APP) down
