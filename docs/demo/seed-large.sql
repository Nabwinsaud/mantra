-- A larger multi-schema AI platform for exercising the schema viewer.
CREATE SCHEMA auth;
CREATE SCHEMA billing;
CREATE SCHEMA rag;
CREATE SCHEMA evals;

CREATE TABLE auth.organizations (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), name text NOT NULL, slug text NOT NULL UNIQUE, created_at timestamptz NOT NULL DEFAULT now());
CREATE TABLE auth.members (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL REFERENCES auth.organizations(id) ON DELETE CASCADE, email text NOT NULL UNIQUE, display_name text, created_at timestamptz NOT NULL DEFAULT now());
CREATE TABLE auth.api_keys (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL REFERENCES auth.organizations(id), created_by uuid REFERENCES auth.members(id) ON DELETE SET NULL, prefix text NOT NULL UNIQUE, revoked_at timestamptz);

CREATE TABLE rag.collections (id serial PRIMARY KEY, organization_id uuid NOT NULL REFERENCES auth.organizations(id), name text NOT NULL, embedding_model text NOT NULL);
CREATE TABLE rag.documents (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, collection_id int NOT NULL REFERENCES rag.collections(id) ON DELETE CASCADE, source_url text, title text NOT NULL, metadata jsonb NOT NULL DEFAULT '{}', ingested_at timestamptz NOT NULL DEFAULT now());
CREATE TABLE rag.chunks (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, document_id bigint NOT NULL REFERENCES rag.documents(id) ON DELETE CASCADE, position int NOT NULL, content text NOT NULL, embedding real[] NOT NULL, token_count int NOT NULL);
CREATE TABLE rag.retrievals (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, message_id bigint REFERENCES public.messages(id), chunk_id bigint NOT NULL REFERENCES rag.chunks(id), score real NOT NULL);

CREATE TABLE evals.datasets (id serial PRIMARY KEY, name text NOT NULL UNIQUE, description text);
CREATE TABLE evals.cases (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, dataset_id int NOT NULL REFERENCES evals.datasets(id), input jsonb NOT NULL, expected text);
CREATE TABLE evals.runs (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, dataset_id int NOT NULL REFERENCES evals.datasets(id), agent_id bigint NOT NULL REFERENCES public.agents(id), started_at timestamptz NOT NULL DEFAULT now(), finished_at timestamptz);
CREATE TABLE evals.results (run_id bigint NOT NULL REFERENCES evals.runs(id) ON DELETE CASCADE, case_id bigint NOT NULL REFERENCES evals.cases(id), passed boolean NOT NULL, score real, output text, PRIMARY KEY (run_id, case_id));

CREATE TYPE billing.invoice_status AS ENUM ('draft', 'open', 'paid', 'void');
CREATE TABLE billing.plans (id serial PRIMARY KEY, code text NOT NULL UNIQUE, monthly_cents int NOT NULL, included_tokens bigint NOT NULL);
CREATE TABLE billing.subscriptions (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL UNIQUE REFERENCES auth.organizations(id), plan_id int NOT NULL REFERENCES billing.plans(id), started_at timestamptz NOT NULL DEFAULT now(), cancelled_at timestamptz);
CREATE TABLE billing.usage_records (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, subscription_id uuid NOT NULL REFERENCES billing.subscriptions(id), agent_id bigint REFERENCES public.agents(id), input_tokens bigint NOT NULL, output_tokens bigint NOT NULL, recorded_at timestamptz NOT NULL DEFAULT now());
CREATE TABLE billing.invoices (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, subscription_id uuid NOT NULL REFERENCES billing.subscriptions(id), status billing.invoice_status NOT NULL DEFAULT 'draft', total_cents int NOT NULL, issued_at timestamptz, due_at timestamptz);

ALTER TABLE public.agents ADD COLUMN organization_id uuid REFERENCES auth.organizations(id);
CREATE VIEW public.agent_tool_stats AS
SELECT a.name, t.tool_name, count(*) AS calls, avg(t.latency_ms) AS avg_latency_ms
FROM public.tool_calls t
JOIN public.messages m ON m.id = t.message_id
JOIN public.conversations c ON c.id = m.conversation_id
JOIN public.agents a ON a.id = c.agent_id
GROUP BY a.name, t.tool_name;
