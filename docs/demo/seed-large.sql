-- A larger multi-schema database for exercising the schema viewer.
CREATE SCHEMA auth;
CREATE SCHEMA billing;
CREATE SCHEMA catalog;

CREATE TABLE auth.organizations (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), name text NOT NULL, slug text NOT NULL UNIQUE, created_at timestamptz NOT NULL DEFAULT now());
CREATE TABLE auth.users (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL REFERENCES auth.organizations(id) ON DELETE CASCADE, email text NOT NULL UNIQUE, display_name text, password_hash text NOT NULL, last_login_at timestamptz, created_at timestamptz NOT NULL DEFAULT now());
COMMENT ON COLUMN auth.users.password_hash IS 'argon2id hash; never logged';
CREATE TABLE auth.roles (id serial PRIMARY KEY, name text NOT NULL UNIQUE, description text);
CREATE TABLE auth.user_roles (user_id uuid NOT NULL REFERENCES auth.users(id) ON DELETE CASCADE, role_id int NOT NULL REFERENCES auth.roles(id), granted_at timestamptz NOT NULL DEFAULT now(), PRIMARY KEY (user_id, role_id));
CREATE TABLE auth.sessions (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), user_id uuid NOT NULL REFERENCES auth.users(id) ON DELETE CASCADE, user_agent text, ip inet, expires_at timestamptz NOT NULL);
CREATE TABLE auth.api_keys (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL REFERENCES auth.organizations(id), created_by uuid REFERENCES auth.users(id) ON DELETE SET NULL, prefix text NOT NULL UNIQUE, revoked_at timestamptz);

CREATE TABLE catalog.categories (id serial PRIMARY KEY, parent_id int REFERENCES catalog.categories(id), name text NOT NULL);
CREATE TABLE catalog.brands (id serial PRIMARY KEY, name text NOT NULL UNIQUE, website text);
CREATE TABLE catalog.items (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, category_id int NOT NULL REFERENCES catalog.categories(id), brand_id int REFERENCES catalog.brands(id), sku text NOT NULL UNIQUE, title text NOT NULL, description text, attributes jsonb NOT NULL DEFAULT '{}', price_cents int NOT NULL, active boolean NOT NULL DEFAULT true);
CREATE TABLE catalog.item_images (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, item_id bigint NOT NULL REFERENCES catalog.items(id) ON DELETE CASCADE, url text NOT NULL, position smallint NOT NULL DEFAULT 0);
CREATE TABLE catalog.inventory (item_id bigint PRIMARY KEY REFERENCES catalog.items(id), warehouse text NOT NULL, on_hand int NOT NULL DEFAULT 0, reserved int NOT NULL DEFAULT 0);
CREATE TABLE catalog.reviews (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, item_id bigint NOT NULL REFERENCES catalog.items(id) ON DELETE CASCADE, author_id uuid REFERENCES auth.users(id) ON DELETE SET NULL, rating smallint NOT NULL CHECK (rating BETWEEN 1 AND 5), body text, created_at timestamptz NOT NULL DEFAULT now());

CREATE TYPE billing.invoice_status AS ENUM ('draft', 'open', 'paid', 'void');
CREATE TABLE billing.plans (id serial PRIMARY KEY, code text NOT NULL UNIQUE, monthly_cents int NOT NULL, seats int);
CREATE TABLE billing.subscriptions (id uuid PRIMARY KEY DEFAULT gen_random_uuid(), organization_id uuid NOT NULL UNIQUE REFERENCES auth.organizations(id), plan_id int NOT NULL REFERENCES billing.plans(id), started_at timestamptz NOT NULL DEFAULT now(), cancelled_at timestamptz);
CREATE TABLE billing.invoices (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, subscription_id uuid NOT NULL REFERENCES billing.subscriptions(id), status billing.invoice_status NOT NULL DEFAULT 'draft', total_cents int NOT NULL, issued_at timestamptz, due_at timestamptz);
CREATE TABLE billing.invoice_lines (invoice_id bigint NOT NULL REFERENCES billing.invoices(id) ON DELETE CASCADE, line_no int NOT NULL, description text NOT NULL, amount_cents int NOT NULL, PRIMARY KEY (invoice_id, line_no));
CREATE TABLE billing.payments (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, invoice_id bigint NOT NULL REFERENCES billing.invoices(id), provider text NOT NULL, provider_ref text NOT NULL, amount_cents int NOT NULL, paid_at timestamptz NOT NULL DEFAULT now(), UNIQUE (provider, provider_ref));

ALTER TABLE public.customers ADD COLUMN user_id uuid UNIQUE REFERENCES auth.users(id);
ALTER TABLE public.order_items ADD COLUMN catalog_item_id bigint REFERENCES catalog.items(id);
CREATE TABLE public.shipments (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, order_id bigint NOT NULL REFERENCES public.orders(id), carrier text NOT NULL, tracking_number text, shipped_at timestamptz, delivered_at timestamptz);
CREATE TABLE public.audit_log (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, actor_id uuid, action text NOT NULL, payload jsonb, at timestamptz NOT NULL DEFAULT now());
CREATE VIEW public.order_totals AS SELECT o.id AS order_id, sum(p.price * oi.quantity) AS total FROM public.orders o JOIN public.order_items oi ON oi.order_id = o.id JOIN public.products p ON p.id = oi.product_id GROUP BY o.id;
