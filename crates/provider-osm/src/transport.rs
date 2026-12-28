//! Overpass query builder and transport boundary.
//! Builds Overpass QL queries, validates WGS84 bounding boxes, adds client timeout headroom,
//! and classifies HTTP, body-read, JSON, rate-limit, and Overpass `remark` errors.

use crate::height::PROVIDER;
use opensun_data_model::{Failure, OpenSunResult};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const DEFAULT_ENDPOINT: &str = "https://overpass-api.de/api/interpreter";
pub const DEFAULT_SERVER_TIMEOUT_MS: u64 = 30_000;
/// Headroom between Overpass server `[timeout:...]` budget and client abort deadline,
/// allowing Overpass's own timeout `remark` diagnostic to arrive before client cancellation.
pub const CLIENT_HEADROOM_MS: u64 = 5_000;

/// WGS84 bounding box in degrees (`south < north`, `west < east`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OverpassBBox {
    pub south: f64,
    pub west: f64,
    pub north: f64,
    pub east: f64,
}

pub type BBox = OverpassBBox;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverpassFetchError {
    Timeout,
    Network(String),
    BodyRead(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverpassRawResponse {
    pub status: u16,
    pub retry_after: Option<String>,
    pub text: String,
}

#[allow(async_fn_in_trait)]
pub trait OverpassTransport {
    async fn post_overpass(
        &self,
        endpoint: &str,
        body: &str,
        timeout_ms: u64,
    ) -> Result<OverpassRawResponse, OverpassFetchError>;
}

/// Build an Overpass QL query fetching buildings, building parts, and vegetation in one pass.
pub fn build_query(bbox: &OverpassBBox, timeout_seconds: u32) -> String {
    let b = format!("{},{},{},{}", bbox.south, bbox.west, bbox.north, bbox.east);
    [
        format!("[out:json][timeout:{timeout_seconds}];"),
        "(".to_string(),
        format!("  way[\"building\"]({b});"),
        format!("  relation[\"building\"]({b});"),
        format!("  way[\"building:part\"]({b});"),
        format!("  node[\"natural\"=\"tree\"]({b});"),
        format!("  way[\"natural\"=\"tree_row\"]({b});"),
        format!("  way[\"barrier\"=\"hedge\"]({b});"),
        format!("  way[\"natural\"=\"wood\"]({b});"),
        format!("  relation[\"natural\"=\"wood\"]({b});"),
        format!("  way[\"landuse\"=\"forest\"]({b});"),
        format!("  relation[\"landuse\"=\"forest\"]({b});"),
        ");".to_string(),
        "out body;".to_string(),
        ">;".to_string(),
        "out skel qt;".to_string(),
    ]
    .join("\n")
}

fn validate_bbox(b: &OverpassBBox) -> Option<String> {
    for (k, v) in [
        ("south", b.south),
        ("west", b.west),
        ("north", b.north),
        ("east", b.east),
    ] {
        if !v.is_finite() {
            return Some(format!("bbox.{k} is not finite"));
        }
    }
    if b.south < -90.0 || b.north > 90.0 || b.south >= b.north {
        return Some("bbox latitudes out of order or range".to_string());
    }
    if b.west < -180.0 || b.east > 180.0 || b.west >= b.east {
        return Some("bbox longitudes out of order or range".to_string());
    }
    None
}

fn unavailable(detail: impl Into<String>) -> Failure {
    Failure::provider_unavailable(PROVIDER, detail)
}

/// POST the Overpass query and return the decoded JSON body, unparsed.
/// Does not perform retry/backoff so callers retain full scheduling control.
pub async fn fetch_overpass<T: OverpassTransport + ?Sized>(
    transport: &T,
    bbox: &OverpassBBox,
    endpoint: Option<&str>,
    timeout_ms: Option<u64>,
) -> OpenSunResult<Value> {
    if let Some(bbox_err) = validate_bbox(bbox) {
        return Err(Failure::malformed(bbox_err));
    }

    let server_timeout_ms = timeout_ms.unwrap_or(DEFAULT_SERVER_TIMEOUT_MS);
    let client_timeout_ms = server_timeout_ms.saturating_add(CLIENT_HEADROOM_MS);
    let timeout_seconds = u32::try_from(server_timeout_ms.div_ceil(1000)).unwrap_or(u32::MAX);
    let query = build_query(bbox, timeout_seconds);
    let target_endpoint = endpoint.unwrap_or(DEFAULT_ENDPOINT);

    let response = match transport
        .post_overpass(target_endpoint, &query, client_timeout_ms)
        .await
    {
        Ok(resp) => resp,
        Err(OverpassFetchError::Timeout) => {
            return Err(unavailable(format!(
                "Overpass request timed out after {client_timeout_ms} ms"
            )));
        }
        Err(OverpassFetchError::Network(msg)) => {
            return Err(unavailable(format!("Overpass request failed: {msg}")));
        }
        Err(OverpassFetchError::BodyRead(msg)) => {
            return Err(unavailable(format!(
                "Overpass response body could not be read: {msg}"
            )));
        }
    };

    let excerpt: String = response.text.trim().chars().take(200).collect();

    if response.status == 429 || response.status == 504 {
        let retry_suffix = match &response.retry_after {
            Some(ra) => format!(", Retry-After: {ra}"),
            None => String::new(),
        };
        return Err(unavailable(format!(
            "Overpass rate limited or overloaded (HTTP {}{retry_suffix}): {excerpt}",
            response.status
        )));
    }

    if !(200..300).contains(&response.status) {
        return Err(unavailable(format!(
            "Overpass returned HTTP {}: {excerpt}",
            response.status
        )));
    }

    let Ok(body) = serde_json::from_str::<Value>(&response.text) else {
        return Err(unavailable(format!(
            "Overpass returned a non-JSON body: {excerpt}"
        )));
    };

    if let Some(remark) = body
        .as_object()
        .and_then(|o| o.get("remark"))
        .and_then(Value::as_str)
        && !remark.is_empty()
    {
        return Err(unavailable(format!("Overpass remark: {remark}")));
    }

    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;
    use std::future::Future;
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    fn block_on<F: Future>(fut: F) -> F::Output {
        let waker = Waker::noop();
        let mut cx = Context::from_waker(waker);
        let mut fut = pin!(fut);
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(out) => out,
            Poll::Pending => panic!("test transport future unexpectedly returned Pending"),
        }
    }

    struct StubTransport<F>
    where
        F: Fn(&str, &str, u64) -> Result<OverpassRawResponse, OverpassFetchError>,
    {
        handler: F,
        calls: RefCell<Vec<(String, String, u64)>>,
    }

    impl<F> StubTransport<F>
    where
        F: Fn(&str, &str, u64) -> Result<OverpassRawResponse, OverpassFetchError>,
    {
        fn new(handler: F) -> Self {
            Self {
                handler,
                calls: RefCell::new(Vec::new()),
            }
        }
    }

    impl<F> OverpassTransport for StubTransport<F>
    where
        F: Fn(&str, &str, u64) -> Result<OverpassRawResponse, OverpassFetchError>,
    {
        async fn post_overpass(
            &self,
            endpoint: &str,
            body: &str,
            timeout_ms: u64,
        ) -> Result<OverpassRawResponse, OverpassFetchError> {
            self.calls
                .borrow_mut()
                .push((endpoint.to_string(), body.to_string(), timeout_ms));
            (self.handler)(endpoint, body, timeout_ms)
        }
    }

    fn sample_bbox() -> OverpassBBox {
        OverpassBBox {
            south: 52.5,
            west: 13.4,
            north: 52.51,
            east: 13.41,
        }
    }

    fn ok_response(body: &str, status: u16) -> Result<OverpassRawResponse, OverpassFetchError> {
        Ok(OverpassRawResponse {
            status,
            retry_after: None,
            text: body.to_string(),
        })
    }

    #[test]
    fn build_query_requests_buildings_and_vegetation_with_timeout() {
        let q = build_query(&sample_bbox(), 25);
        assert!(q.contains("[out:json][timeout:25]"));
        assert!(q.contains("52.5,13.4,52.51,13.41"));
        assert!(q.contains("way[\"building\"]"));
        assert!(q.contains("node[\"natural\"=\"tree\"]"));
        assert!(q.contains(">;"));
    }

    #[test]
    fn fetch_overpass_posts_query_and_returns_decoded_body() {
        let transport = StubTransport::new(|_, _, _| ok_response("{\"elements\":[]}", 200));
        let res = block_on(fetch_overpass(
            &transport,
            &sample_bbox(),
            Some("https://example.test/api"),
            None,
        ))
        .unwrap();
        assert_eq!(res, json!({ "elements": [] }));

        let calls = transport.calls.borrow();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "https://example.test/api");
        assert!(calls[0].1.contains("[out:json]"));
        assert_eq!(calls[0].2, 35_000);
    }

    #[test]
    fn fetch_overpass_rejects_invalid_bbox_before_network() {
        let transport = StubTransport::new(|_, _, _| panic!("must not be called"));
        let bad_bbox = OverpassBBox {
            south: 52.6,
            west: 13.4,
            north: 52.5,
            east: 13.41,
        };
        let err = block_on(fetch_overpass(&transport, &bad_bbox, None, None)).unwrap_err();
        assert_eq!(err.kind_str(), "malformed-input");
        assert!(transport.calls.borrow().is_empty());

        let nan_bbox = OverpassBBox {
            south: f64::NAN,
            west: 13.4,
            north: 52.51,
            east: 13.41,
        };
        let err_nan = block_on(fetch_overpass(&transport, &nan_bbox, None, None)).unwrap_err();
        assert_eq!(err_nan.kind_str(), "malformed-input");
        assert!(err_nan.detail().contains("bbox.south"));
    }

    #[test]
    fn fetch_overpass_maps_http_errors_and_rate_limits() {
        let t500 = StubTransport::new(|_, _, _| ok_response("nope", 500));
        let err = block_on(fetch_overpass(&t500, &sample_bbox(), None, None)).unwrap_err();
        assert_eq!(
            err,
            Failure::ProviderUnavailable {
                provider: "osm".to_string(),
                detail: "Overpass returned HTTP 500: nope".to_string(),
            }
        );

        let t400 =
            StubTransport::new(|_, _, _| ok_response("line 3: parse error: ')' expected", 400));
        let err400 = block_on(fetch_overpass(&t400, &sample_bbox(), None, None)).unwrap_err();
        assert!(err400.detail().contains("parse error"));

        let t429 = StubTransport::new(|_, _, _| {
            Ok(OverpassRawResponse {
                status: 429,
                retry_after: Some("17".to_string()),
                text: "slow down".to_string(),
            })
        });
        let err429 = block_on(fetch_overpass(&t429, &sample_bbox(), None, None)).unwrap_err();
        assert!(err429.detail().contains("rate limited"));
        assert!(err429.detail().contains("Retry-After: 17"));

        let t504 = StubTransport::new(|_, _, _| {
            Ok(OverpassRawResponse {
                status: 504,
                retry_after: None,
                text: "gateway timeout".to_string(),
            })
        });
        let err504 = block_on(fetch_overpass(&t504, &sample_bbox(), None, None)).unwrap_err();
        assert!(err504.detail().contains("HTTP 504"));
    }

    #[test]
    fn fetch_overpass_handles_body_read_timeout_headroom_non_json_remark_and_network() {
        // mid-response body read failure
        let t_body = StubTransport::new(|_, _, _| {
            Err(OverpassFetchError::BodyRead("connection reset".to_string()))
        });
        let err_body = block_on(fetch_overpass(&t_body, &sample_bbox(), None, None)).unwrap_err();
        assert_eq!(err_body.kind_str(), "provider-unavailable");
        assert!(err_body.detail().contains("connection reset"));

        // 5000 ms client headroom over 30000 ms server budget -> 35000 ms
        let t_headroom = StubTransport::new(|_, _, _| Err(OverpassFetchError::Timeout));
        let err_headroom = block_on(fetch_overpass(
            &t_headroom,
            &sample_bbox(),
            None,
            Some(30_000),
        ))
        .unwrap_err();
        assert!(err_headroom.detail().contains("35000 ms"));

        // short timeout
        let err_short =
            block_on(fetch_overpass(&t_headroom, &sample_bbox(), None, Some(5))).unwrap_err();
        assert_eq!(err_short.kind_str(), "provider-unavailable");
        assert!(err_short.detail().contains("timed out"));

        // non-JSON body
        let t_html = StubTransport::new(|_, _, _| ok_response("<html>error</html>", 200));
        let err_html = block_on(fetch_overpass(&t_html, &sample_bbox(), None, None)).unwrap_err();
        assert_eq!(err_html.kind_str(), "provider-unavailable");
        assert!(err_html.detail().contains("non-JSON"));

        // Overpass remark inside HTTP 200
        let t_remark = StubTransport::new(|_, _, _| {
            ok_response(
                "{\"elements\":[],\"remark\":\"runtime error: Query timed out\"}",
                200,
            )
        });
        let err_remark =
            block_on(fetch_overpass(&t_remark, &sample_bbox(), None, None)).unwrap_err();
        assert!(err_remark.detail().contains("Query timed out"));

        // network failure
        let t_net = StubTransport::new(|_, _, _| {
            Err(OverpassFetchError::Network("fetch failed".to_string()))
        });
        let err_net = block_on(fetch_overpass(&t_net, &sample_bbox(), None, None)).unwrap_err();
        assert!(err_net.detail().contains("fetch failed"));
    }
}
