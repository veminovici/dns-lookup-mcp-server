use anyhow::Result;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::CallToolResult;
use rmcp::ErrorData as McpError;
use rmcp::model::ErrorCode;
use rmcp::model::Content;
use rmcp::{tool, tool_router, tool_handler, ServerHandler};
use rmcp::model::ServerInfo;
use rmcp::model::ProtocolVersion;
use rmcp::model::ServerCapabilities;
use rmcp::model::Implementation;
use rmcp::{transport::stdio, ServiceExt};

use std::borrow::Cow;
use serde::Deserialize;

#[derive(Clone, Debug)]
pub struct DnsService {
    tool_router: ToolRouter<DnsService>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct DnsLookupRequest {
    #[schemars(description = "The domain name to lookup")]
    pub domain: String,
}

#[tool_router]
impl DnsService {
    pub fn new() -> Self {
        Self {
            tool_router: Self::tool_router(),
        }
    }

    #[tool(description = "Perform DNS lookup for a domain name")]
    async fn dns_lookup( &self,
        Parameters(request): Parameters<DnsLookupRequest>) -> Result<CallToolResult, McpError> {
            let response = reqwest::get(format!(
                "https://api.hackertarget.com/dnslookup/?q={}",
                request.domain
            )).await.map_err(|e| McpError {
                code: ErrorCode(-32603),
                message: Cow::from(format!("Request failed: {}", e)),
                data: None,
            })?;
    
            let text = response.text().await.map_err(|e| McpError {
                code: ErrorCode(-32603),
                message: Cow::from(format!("Failed to read response: {}", e)),
                data: None,
            })?;
    
            Ok(CallToolResult::success(vec![Content::text(text)]))
    }
}

#[tool_handler]
impl ServerHandler for DnsService {
    fn get_info(&self) -> ServerInfo {
        ServerInfo {
            protocol_version: ProtocolVersion::V_2024_11_05,
            capabilities: ServerCapabilities::builder().enable_tools().build(),
            server_info: Implementation::from_build_env(),
            instructions: Some("A DNS lookup service that queries domain information using the HackerTarget API. Use the dns_lookup tool to perform DNS lookups for any domain name.".to_string()),
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    // Create an instance of our DNS service
    let service = DnsService::new().serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}