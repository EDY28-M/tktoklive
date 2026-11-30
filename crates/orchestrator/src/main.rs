//! Binary entry point: the orchestrator logic lives in the library so the cognitive agent, the LLM transport and the
//! offline transcript evaluator can be tested and reused without starting the HTTP server.

#[tokio::main]
async fn main() {
    orchestrator::run().await;
}
