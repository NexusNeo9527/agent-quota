use serde_json::Value;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Networking::WinHttp::{
    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
};

const MAX_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}

pub fn http_request(
    method: &str,
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<HttpResponse, String> {
    unsafe {
        let agent = wide("AgentQuota/3.0");
        let host_w = wide(host);
        let path_w = wide(path);
        let verb_w = wide(method);

        let mut session = WinHttpOpen(
            agent.as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        );
        if session.is_null() {
            session = WinHttpOpen(
                agent.as_ptr(),
                WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
                null(),
                null(),
                0,
            );
        }
        if session.is_null() {
            return Err("无法初始化网络会话".into());
        }

        let _ = WinHttpSetTimeouts(session, 4_000, 5_000, 5_000, 8_000);

        let connect = WinHttpConnect(session, host_w.as_ptr(), 443, 0);
        if connect.is_null() {
            WinHttpCloseHandle(session);
            return Err(format!("无法连接 {host}"));
        }

        let request = WinHttpOpenRequest(
            connect,
            verb_w.as_ptr(),
            path_w.as_ptr(),
            null(),
            null(),
            null(),
            WINHTTP_FLAG_SECURE,
        );
        if request.is_null() {
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
            return Err(format!("无法创建请求 {host}{path}"));
        }

        let mut header_block = String::new();
        for (name, val) in headers {
            header_block.push_str(name);
            header_block.push_str(": ");
            header_block.push_str(val);
            header_block.push_str("\r\n");
        }
        let headers_w = if header_block.is_empty() {
            None
        } else {
            Some(wide(&header_block))
        };

        let (hdr_ptr, hdr_len) = match headers_w.as_ref() {
            Some(h) => (h.as_ptr(), u32::MAX),
            None => (null(), 0),
        };
        let (body_ptr, body_len) = match body {
            Some(b) if !b.is_empty() => (b.as_ptr().cast(), b.len() as u32),
            _ => (null(), 0),
        };

        let sent = WinHttpSendRequest(
            request,
            hdr_ptr,
            hdr_len,
            body_ptr,
            body_len,
            body_len,
            0,
        ) != 0;
        let received = sent && WinHttpReceiveResponse(request, null_mut()) != 0;
        if !received {
            WinHttpCloseHandle(request);
            WinHttpCloseHandle(connect);
            WinHttpCloseHandle(session);
            return Err(format!("请求 {host} 失败或超时"));
        }

        let mut status_code: u32 = 0;
        let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status_code as *mut u32).cast(),
            &mut status_size,
            null_mut(),
        );

        let mut bytes = Vec::new();
        loop {
            let mut available = 0u32;
            if WinHttpQueryDataAvailable(request, &mut available) == 0 || available == 0 {
                break;
            }
            if bytes.len() + available as usize > MAX_RESPONSE_BYTES {
                WinHttpCloseHandle(request);
                WinHttpCloseHandle(connect);
                WinHttpCloseHandle(session);
                return Err(format!("{host} 返回内容过大"));
            }
            let start = bytes.len();
            bytes.resize(start + available as usize, 0);
            let mut read = 0u32;
            if WinHttpReadData(
                request,
                bytes[start..].as_mut_ptr().cast(),
                available,
                &mut read,
            ) == 0
            {
                break;
            }
            bytes.truncate(start + read as usize);
        }

        WinHttpCloseHandle(request);
        WinHttpCloseHandle(connect);
        WinHttpCloseHandle(session);

        let text = String::from_utf8_lossy(&bytes).into_owned();
        Ok(HttpResponse {
            status: status_code as u16,
            body: text,
        })
    }
}

pub fn get_json(host: &str, path: &str, headers: &[(&str, &str)]) -> Result<(u16, Value), String> {
    let resp = http_request("GET", host, path, headers, None)?;
    if resp.body.trim().is_empty() {
        return Ok((resp.status, Value::Null));
    }
    let json = serde_json::from_str(&resp.body)
        .map_err(|_| format!("无法解析 {host} 返回的 JSON (HTTP {})", resp.status))?;
    Ok((resp.status, json))
}

pub fn post_json(
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    payload: &Value,
) -> Result<(u16, Value), String> {
    let encoded = payload.to_string();
    let mut all_headers = Vec::with_capacity(headers.len() + 1);
    all_headers.extend_from_slice(headers);
    if !headers
        .iter()
        .any(|(k, _)| k.eq_ignore_ascii_case("Content-Type"))
    {
        all_headers.push(("Content-Type", "application/json"));
    }
    let resp = http_request("POST", host, path, &all_headers, Some(encoded.as_bytes()))?;
    if resp.body.trim().is_empty() {
        return Ok((resp.status, Value::Null));
    }
    let json = serde_json::from_str(&resp.body)
        .map_err(|_| format!("无法解析 {host} 返回的 JSON (HTTP {})", resp.status))?;
    Ok((resp.status, json))
}
