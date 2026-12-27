//! A PostgreSQL server and optional transaction pool on an isolated Docker network.
use sisa_lock_core::backend::Owner;
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt,
    core::{IntoContainerPort, WaitFor},
    runners::AsyncRunner,
};

/// Disposable PostgreSQL for one test.
#[derive(Debug)]
pub struct Postgres {
    server: ContainerAsync<GenericImage>,
    network: String,
}

impl Postgres {
    /// Start POSTGRES_IMAGE, defaulting to PostgreSQL 19.
    pub async fn start() -> Self {
        let image = std::env::var("POSTGRES_IMAGE").unwrap_or_else(|_| "postgres:19-alpine".into());
        let (repo, tag) = image.rsplit_once(':').expect("POSTGRES_IMAGE needs a tag");
        let network = format!("locks-{}", Owner::new().as_str());
        let server = GenericImage::new(repo, tag)
            .with_exposed_port(5432.tcp())
            .with_wait_for(WaitFor::message_on_stdout(
                "PostgreSQL init process complete",
            ))
            .with_wait_for(WaitFor::message_on_stderr(
                "database system is ready to accept connections",
            ))
            .with_network(network.clone())
            .with_container_name(network.clone())
            .with_env_var("POSTGRES_PASSWORD", "test")
            .start()
            .await
            .unwrap();
        Self { server, network }
    }
    /// Direct URL.
    pub async fn url(&self) -> String {
        url(&self.server).await
    }
    /// Freeze the database.
    pub async fn pause(&self) {
        self.server.pause().await.unwrap();
    }
    /// Resume the database.
    pub async fn unpause(&self) {
        self.server.unpause().await.unwrap();
    }
    /// Keep the returned container alive while using its URL.
    pub async fn bouncer(&self) -> (ContainerAsync<GenericImage>, String) {
        let proxy = GenericImage::new("edoburu/pgbouncer", "latest")
            .with_exposed_port(5432.tcp())
            .with_wait_for(WaitFor::message_on_stderr("process up"))
            .with_digest("sha256:60da975e9d47dd4785df5f855ee803dd54a185cc9509a6c81497b18756cabc08")
            .with_network(self.network.clone())
            .with_env_var("DB_HOST", &self.network)
            .with_env_var("DB_USER", "postgres")
            .with_env_var("DB_PASSWORD", "test")
            .with_env_var("DB_NAME", "postgres")
            .with_env_var("AUTH_TYPE", "scram-sha-256")
            .with_env_var("POOL_MODE", "transaction")
            .start()
            .await
            .unwrap();
        let address = url(&proxy).await;
        (proxy, address)
    }
}

async fn url(server: &ContainerAsync<GenericImage>) -> String {
    let port = server.get_host_port_ipv4(5432).await.unwrap();
    crate::wait_for_port(port).await;
    format!("postgres://postgres:test@127.0.0.1:{port}/postgres")
}
