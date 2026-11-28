//! One server, which a test can stop, restart, freeze and cut off.

use redis::{Client, aio::ConnectionManager};
use testcontainers::{
    ContainerAsync, GenericImage, ImageExt, core::IntoContainerPort, runners::AsyncRunner,
};

use crate::server::{Server, image, wait_for_ping};

/// The server `REDIS_URL` names, for running the tests without Docker.
fn external_url() -> Option<String> {
    std::env::var("REDIS_URL")
        .ok()
        .filter(|url| !url.is_empty())
}

/// A Redis server of its own for one test, in Docker. It is removed when this value drops.
///
/// `REDIS_IMAGE` picks the image, such as `valkey/valkey:8-alpine`; the default is
/// `redis:8-alpine`. Without Docker, `REDIS_URL` points [`start`](Self::start) at a server that is
/// already running; the tests then share it, and the ones that stop, freeze or restart it fail.
#[derive(Debug)]
pub struct Redis {
    /// `None` on the server `REDIS_URL` names.
    container: Option<ContainerAsync<GenericImage>>,
    url: String,
    restartable: bool,
}

impl Redis {
    /// A server on a host port Docker picks, or the one `REDIS_URL` names.
    pub async fn start() -> Self {
        if let Some(url) = external_url() {
            let redis = Self {
                container: None,
                url,
                restartable: false,
            };
            redis.wait_until_ready().await;
            return redis;
        }

        let container = image()
            .with_exposed_port(6379.tcp())
            .with_cmd(Server::current().serve(6379))
            .start()
            .await
            .expect("Docker must be running to start Redis for the tests");
        let port = container.get_host_port_ipv4(6379).await.unwrap();

        Self::ready(container, port, false).await
    }

    /// A server that keeps its address across [`stop`](Self::stop) and [`restart`](Self::restart).
    /// Docker gives a restarted container a new host port unless it was told one, so this picks a
    /// free port first. Another process can take that port before Docker binds it, so only tests
    /// that restart the server use this.
    pub async fn start_restartable() -> Self {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let container = image()
            .with_mapped_port(port, 6379.tcp())
            .with_cmd(Server::current().serve(6379))
            .start()
            .await
            .expect("Docker must be running to start Redis for the tests");

        Self::ready(container, port, true).await
    }

    async fn ready(container: ContainerAsync<GenericImage>, port: u16, restartable: bool) -> Self {
        let redis = Self {
            container: Some(container),
            url: format!("redis://127.0.0.1:{port}"),
            restartable,
        };

        redis.wait_until_ready().await;
        redis
    }

    async fn wait_until_ready(&self) {
        wait_for_ping(&self.client()).await;
    }

    fn container(&self) -> &ContainerAsync<GenericImage> {
        self.container
            .as_ref()
            .expect("this test stops or freezes its server, so it needs Docker, not REDIS_URL")
    }

    /// Kills the server, as a crash would: connections close and new ones are refused.
    pub async fn stop(&self) {
        self.container().stop_with_timeout(Some(0)).await.unwrap();
    }

    /// Starts a stopped server again at the same address, and waits until it answers.
    pub async fn restart(&self) {
        assert!(
            self.restartable,
            "only a server from `Redis::start_restartable` keeps its address"
        );
        self.container().start().await.unwrap();
        self.wait_until_ready().await;
    }

    /// The server's `redis://` URL.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// A client for the server.
    pub fn client(&self) -> Client {
        Client::open(self.url.as_str()).unwrap()
    }

    /// A connection to the server that reconnects by itself.
    pub async fn connection(&self) -> ConnectionManager {
        ConnectionManager::new(self.client()).await.unwrap()
    }

    /// Freezes the server: connections stay open but nothing answers, as on a network that drops
    /// traffic silently.
    pub async fn pause(&self) {
        self.container().pause().await.unwrap();
    }

    /// Ends a [`pause`](Self::pause): the server answers again.
    pub async fn unpause(&self) {
        self.container().unpause().await.unwrap();
    }
}
