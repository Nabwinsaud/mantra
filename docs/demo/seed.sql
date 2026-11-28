CREATE TABLE customers (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text NOT NULL,
    email text NOT NULL UNIQUE,
    country text NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE products (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    name text NOT NULL,
    price numeric(10,2) NOT NULL,
    stock integer NOT NULL DEFAULT 0
);
CREATE TABLE orders (
    id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    customer_id bigint NOT NULL REFERENCES customers(id),
    status text NOT NULL DEFAULT 'pending',
    placed_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE order_items (
    order_id bigint NOT NULL REFERENCES orders(id),
    product_id bigint NOT NULL REFERENCES products(id),
    quantity integer NOT NULL,
    PRIMARY KEY (order_id, product_id)
);
INSERT INTO customers (name, email, country) VALUES
 ('Ada Lovelace','ada@example.com','UK'),
 ('Linus Torvalds','linus@example.com','Finland'),
 ('Grace Hopper','grace@example.com','USA'),
 ('Ken Thompson','ken@example.com','USA'),
 ('Margaret Hamilton','margaret@example.com','USA'),
 ('Edsger Dijkstra','edsger@example.com','Netherlands');
INSERT INTO products (name, price, stock) VALUES
 ('Mechanical keyboard',129.00,42),('Ultrawide monitor',499.99,8),
 ('USB-C dock',89.50,120),('Desk lamp',34.90,60),('Noise-cancelling headphones',249.00,15);
INSERT INTO orders (customer_id, status) VALUES (1,'shipped'),(2,'pending'),(3,'shipped'),(1,'delivered'),(5,'pending'),(6,'shipped');
INSERT INTO order_items VALUES (1,1,1),(1,4,2),(2,2,1),(3,3,2),(3,5,1),(4,5,1),(5,1,1),(6,2,2);
