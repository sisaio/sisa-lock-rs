CREATE SEQUENCE sisa_lock_fence AS bigint NO CYCLE CACHE 1;
CREATE TABLE sisa_locks (
    name text COLLATE "C" PRIMARY KEY,
    owner text COLLATE "C" NOT NULL,
    fence bigint NOT NULL DEFAULT nextval('sisa_lock_fence'),
    expires_at timestamptz NOT NULL
);
CREATE INDEX sisa_locks_expiry ON sisa_locks (expires_at);
