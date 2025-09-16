use anyhow::Result;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing::{error, info, warn};
use trust_dns_resolver::{
    config::{ResolverConfig, ResolverOpts},
    Resolver,
    Name,
};
use trust_dns_proto::rr::RecordType;

#[derive(Debug, Serialize, Deserialize)]
struct McpRequest {
    jsonrpc: String,
    id: Option<serde_json::Value>,
    method: String,
    params: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize)]
struct McpResponse {
    jsonrpc: String,
    id: Option<serde_json::Value>,
    result: Option<serde_json::Value>,
    error: Option<McpError>,
}

#[derive(Debug, Serialize, Deserialize)]
struct McpError {
    code: i32,
    message: String,
    data: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize)]
struct DnsLookupResult {
    domain: String,
    records: Vec<DnsRecord>,
}

#[derive(Debug, Serialize, Deserialize)]
struct DnsRecord {
    record_type: String,
    value: String,
    ttl: u32,
}

struct DnsLookupServer {
    resolver: Resolver,
}

impl DnsLookupServer {
    fn new() -> Result<Self> {
        let resolver = Resolver::new(ResolverConfig::default(), ResolverOpts::default())?;
        Ok(Self { resolver })
    }

    async fn handle_request(&self, request: McpRequest) -> McpResponse {
        match request.method.as_str() {
            "dns/lookup" => self.handle_dns_lookup(request).await,
            "initialize" => self.handle_initialize(request),
            _ => McpResponse {
                jsonrpc: "2.0".to_string(),
                id: request.id,
                result: None,
                error: Some(McpError {
                    code: -32601,
                    message: "Method not found".to_string(),
                    data: None,
                }),
            },
        }
    }

    fn handle_initialize(&self, request: McpRequest) -> McpResponse {
        info!("Received initialize request");
        McpResponse {
            jsonrpc: "2.0".to_string(),
            id: request.id,
            result: Some(serde_json::json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {
                        "listChanged": true
                    }
                },
                "serverInfo": {
                    "name": "dns-lookup-mcp-server",
                    "version": "0.1.0"
                }
            })),
            error: None,
        }
    }

    async fn handle_dns_lookup(&self, request: McpRequest) -> McpResponse {
        let domain = match &request.params {
            Some(params) => {
                if let Some(domain) = params.get("domain").and_then(|v| v.as_str()) {
                    domain.to_string()
                } else {
                    return McpResponse {
                        jsonrpc: "2.0".to_string(),
                        id: request.id,
                        result: None,
                        error: Some(McpError {
                            code: -32602,
                            message: "Invalid params: domain is required".to_string(),
                            data: None,
                        }),
                    };
                }
            }
            None => {
                return McpResponse {
                    jsonrpc: "2.0".to_string(),
                    id: request.id,
                    result: None,
                    error: Some(McpError {
                        code: -32602,
                        message: "Invalid params: params is required".to_string(),
                        data: None,
                    }),
                };
            }
        };

        info!("Looking up DNS records for domain: {}", domain);

        let mut records = Vec::new();

        // Parse domain name
        let name = match Name::parse(&domain, None) {
            Ok(name) => name,
            Err(e) => {
                return McpResponse {
                    jsonrpc: "2.0".to_string(),
                    id: request.id,
                    result: None,
                    error: Some(McpError {
                        code: -32602,
                        message: format!("Invalid domain name: {}", e),
                        data: None,
                    }),
                };
            }
        };

        // Look up A records
        if let Ok(response) = self.resolver.lookup_ip(&domain) {
            for ip in response.iter() {
                records.push(DnsRecord {
                    record_type: "A".to_string(),
                    value: ip.to_string(),
                    ttl: 300, // Default TTL
                });
            }
        }

        // Look up AAAA records
        if let Ok(response) = self.resolver.ipv6_lookup(&domain) {
            for ip in response.iter() {
                records.push(DnsRecord {
                    record_type: "AAAA".to_string(),
                    value: ip.to_string(),
                    ttl: 300, // Default TTL
                });
            }
        }

        // Look up CNAME records
        if let Ok(response) = self.resolver.lookup(name.clone(), RecordType::CNAME) {
            for record in response.record_iter() {
                if let Some(cname) = record.data().and_then(|data| data.as_cname()) {
                    records.push(DnsRecord {
                        record_type: "CNAME".to_string(),
                        value: cname.to_string(),
                        ttl: record.ttl(),
                    });
                }
            }
        }

        // Look up MX records
        if let Ok(response) = self.resolver.mx_lookup(&domain) {
            for mx in response.iter() {
                records.push(DnsRecord {
                    record_type: "MX".to_string(),
                    value: format!("{} {}", mx.preference(), mx.exchange()),
                    ttl: 300, // Default TTL
                });
            }
        }

        // Look up TXT records
        if let Ok(response) = self.resolver.txt_lookup(&domain) {
            for txt in response.iter() {
                for data in txt.iter() {
                    records.push(DnsRecord {
                        record_type: "TXT".to_string(),
                        value: String::from_utf8_lossy(data).to_string(),
                        ttl: 300, // Default TTL
                    });
                }
            }
        }

        let result = DnsLookupResult {
            domain: domain.clone(),
            records,
        };

        McpResponse {
            jsonrpc: "2.0".to_string(),
            id: request.id,
            result: Some(serde_json::to_value(result).unwrap()),
            error: None,
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt::init();

    info!("Starting DNS Lookup MCP Server");

    let server = DnsLookupServer::new()?;
    let listener = TcpListener::bind("127.0.0.1:3000").await?;
    info!("Server listening on 127.0.0.1:3000");

    loop {
        let (stream, addr) = listener.accept().await?;
        info!("New connection from: {}", addr);

        let server = server.clone();
        tokio::spawn(async move {
            if let Err(e) = handle_connection(stream, server).await {
                error!("Error handling connection: {}", e);
            }
        });
    }
}

async fn handle_connection(
    mut stream: tokio::net::TcpStream,
    server: DnsLookupServer,
) -> Result<()> {
    let (reader, mut writer) = stream.split();
    let mut reader = tokio::io::BufReader::new(reader);
    let mut line = String::new();

    while reader.read_line(&mut line).await? > 0 {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        info!("Received request: {}", trimmed);

        match serde_json::from_str::<McpRequest>(trimmed) {
            Ok(request) => {
                let response = server.handle_request(request).await;
                let response_json = serde_json::to_string(&response)?;
                writer.write_all(response_json.as_bytes()).await?;
                writer.write_all(b"\n").await?;
                writer.flush().await?;
            }
            Err(e) => {
                warn!("Failed to parse request: {}", e);
                let error_response = McpResponse {
                    jsonrpc: "2.0".to_string(),
                    id: None,
                    result: None,
                    error: Some(McpError {
                        code: -32700,
                        message: "Parse error".to_string(),
                        data: Some(serde_json::Value::String(e.to_string())),
                    }),
                };
                let response_json = serde_json::to_string(&error_response)?;
                writer.write_all(response_json.as_bytes()).await?;
                writer.write_all(b"\n").await?;
                writer.flush().await?;
            }
        }

        line.clear();
    }

    Ok(())
}

// Implement Clone for DnsLookupServer
impl Clone for DnsLookupServer {
    fn clone(&self) -> Self {
        // Create a new resolver instance
        Self {
            resolver: Resolver::new(ResolverConfig::default(), ResolverOpts::default())
                .expect("Failed to create resolver"),
        }
    }
}
