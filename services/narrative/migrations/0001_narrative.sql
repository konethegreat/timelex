-- Written by Kone Tshivhinda & Claude
-- P3-09: narrative service schema: templates, per-client style config, and generated narratives.
-- Run by timelex_migrator with search_path = narrative; the platform bootstrap must have
-- provisioned the service first.

-- Deterministic narrative templates per activity kind, scoped per firm.
CREATE TABLE narrative.templates (
  tenant_id     uuid        NOT NULL,
  id            uuid        NOT NULL,
  activity_kind text        NOT NULL,
  template_key  text        NOT NULL,
  pattern       text        NOT NULL,
  active        boolean     NOT NULL DEFAULT true,
  created_at    timestamptz NOT NULL DEFAULT now(),
  updated_at    timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (tenant_id, id),
  UNIQUE (tenant_id, template_key),
  CONSTRAINT templates_activity_kind CHECK (activity_kind IN (
    'email_sent',
    'email_received',
    'meeting',
    'call',
    'document_edit',
    'document_view',
    'web_research',
    'desktop_focus',
    'manual_entry'
  )),
  CONSTRAINT templates_key_length    CHECK (char_length(template_key) BETWEEN 1 AND 64),
  CONSTRAINT templates_key_chars     CHECK (template_key ~ '^[A-Za-z0-9._:-]+$'),
  CONSTRAINT templates_pattern_len   CHECK (char_length(pattern) BETWEEN 1 AND 1000)
);

-- Per-client narrative style and prohibited-wording rules.
CREATE TABLE narrative.client_styles (
  tenant_id           uuid        NOT NULL,
  client_id           text        NOT NULL,
  tone                text        NOT NULL DEFAULT 'formal',
  max_length          integer     NOT NULL DEFAULT 500,
  prohibited_terms    text[]      NOT NULL DEFAULT '{}',
  prefer_active_voice boolean     NOT NULL DEFAULT true,
  updated_at          timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (tenant_id, client_id),
  CONSTRAINT client_styles_id_length CHECK (char_length(client_id) BETWEEN 1 AND 64),
  CONSTRAINT client_styles_id_chars  CHECK (client_id ~ '^[A-Za-z0-9._:-]+$'),
  CONSTRAINT client_styles_tone      CHECK (tone IN ('formal', 'concise', 'detailed')),
  CONSTRAINT client_styles_max_len   CHECK (max_length BETWEEN 40 AND 2000)
);

-- Generated narratives with cited evidence and number-guard audit metadata.
CREATE TABLE narrative.narratives (
  tenant_id       uuid        NOT NULL,
  id              uuid        NOT NULL,
  matter_id       text        NOT NULL,
  client_id       text        NOT NULL,
  template_key    text        NOT NULL,
  rendered_text   text        NOT NULL,
  cited_event_ids text[]      NOT NULL,
  guard_passed    boolean     NOT NULL,
  fallback_used   boolean     NOT NULL DEFAULT false,
  created_at      timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (tenant_id, id),
  CONSTRAINT narratives_matter_len   CHECK (char_length(matter_id) BETWEEN 1 AND 64),
  CONSTRAINT narratives_client_len   CHECK (char_length(client_id) BETWEEN 1 AND 64),
  CONSTRAINT narratives_key_len      CHECK (char_length(template_key) BETWEEN 1 AND 64),
  CONSTRAINT narratives_text_len     CHECK (char_length(rendered_text) BETWEEN 1 AND 2000),
  CONSTRAINT narratives_evidence_nonempty CHECK (cardinality(cited_event_ids) >= 1)
);

-- Tenancy (ADR-0011): the standard policy on every table.
CALL platform.apply_tenant_rls('narrative.templates');
CALL platform.apply_tenant_rls('narrative.client_styles');
CALL platform.apply_tenant_rls('narrative.narratives');

-- Privileges for the service role.
GRANT SELECT, INSERT, UPDATE ON narrative.templates, narrative.client_styles, narrative.narratives
  TO svc_narrative;
