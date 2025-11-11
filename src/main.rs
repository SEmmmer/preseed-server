use anyhow::{anyhow, bail, Context, Result};
use axum::{
    extract::Path,
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use percent_encoding::percent_decode_str;
use regex::Regex;
use std::net::SocketAddr;

#[tokio::main]
async fn main() -> Result<()> {
    // GET /<hostname>-<username>-preseed.cfg
    let app = Router::new()
        .route("/:slug", get(gen_preseed))
        .route("/healthz", get(|| async { "ok" }));

    let addr: SocketAddr = "0.0.0.0:8080".parse().context("parse listen addr")?;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .context("bind tcp listener")?;
    println!("preseed server listening on http://{addr}");
    axum::serve(listener, app).await.context("serve axum")?;
    Ok(())
}

async fn gen_preseed(Path(slug): Path<String>) -> Response {
    build_response(&slug).unwrap_or_else(|e| {
        let body = format!("bad request: {}\npath must be <hostname>-<username>-preseed.cfg", e);
        (StatusCode::BAD_REQUEST, body).into_response()
    })
}

fn build_response(slug: &str) -> Result<Response> {
    // decode percent-encoding
    let decoded = percent_decode_str(slug).decode_utf8_lossy().to_string();

    // Compile regex each call (simple, no unwrap).
    let re = Regex::new(r"^(?P<host>[A-Za-z0-9.-]+)-(?P<user>[A-Za-z0-9._-]+)-preseed\.cfg$")
        .context("compile regex")?;

    let caps = re
        .captures(&decoded)
        .ok_or_else(|| anyhow!("path not matched"))?;

    let hostname = caps
        .name("host")
        .ok_or_else(|| anyhow!("missing host"))?
        .as_str();
    let username = caps
        .name("user")
        .ok_or_else(|| anyhow!("missing user"))?
        .as_str();

    // Basic validation (optional but helpful)
    if hostname.starts_with('-') || username.starts_with('-') {
        bail!("invalid leading '-'");
    }

    let body = render_preseed(hostname, username);

    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store, no-cache, must-revalidate"),
    );
    headers.insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_str(&format!(
            "inline; filename=\"{}-{}-preseed.cfg\"",
            hostname, username
        ))
            .context("set content-disposition")?,
    );

    Ok((StatusCode::OK, headers, body).into_response())
}

fn render_preseed(hostname: &str, username: &str) -> String {
    format!(
        r#"
### Locale / 时间
d-i debian-installer/locale string en_US.UTF-8
d-i keyboard-configuration/xkb-keymap select us
d-i time/zone string Asia/Shanghai
d-i clock-setup/utc boolean true
d-i clock-setup/ntp boolean true

### 主机名（可被 kernel 参数覆盖）
d-i netcfg/get_hostname string {hostname}
d-i netcfg/get_domain string local


### 网络（DHCP；主机名在启动参数里传 netcfg/get_hostname）
d-i netcfg/choose_interface select auto
d-i netcfg/use_autoconfig boolean true
d-i netcfg/get_domain string local

### 镜像源
d-i mirror/country string manual
d-i mirror/http/hostname string deb.debian.org
d-i mirror/http/directory string /debian
d-i mirror/http/proxy string

### Disk (WIPE /dev/sda!)
d-i partman-auto/disk string /dev/sda
d-i partman-auto/method string regular
d-i partman-auto/choose_recipe select atomic
d-i partman-lvm/device_remove_lvm boolean true
d-i partman-md/device_remove_md boolean true
d-i partman/confirm_write_new_label boolean true
d-i partman-auto/confirm boolean true          # <— 新增
d-i partman/choose_partition select finish
d-i partman/confirm boolean true
d-i partman/confirm_nooverwrite boolean true   # <— 新增

### 账户（按需求：用户 / root 启用）
# 允许弱口令（因为你要求使用 "123"）
d-i user-setup/allow-password-weak boolean true
d-i passwd/allow-password-weak boolean true

# 用户
d-i passwd/user-fullname string {username}
d-i passwd/username string {username}
d-i passwd/user-password password 123
d-i passwd/user-password-again password 123

# root
d-i passwd/root-login boolean true
d-i passwd/root-password password 123
d-i passwd/root-password-again password 123

### 软件选择与常用包
tasksel tasksel/first multiselect standard, ssh-server
popularity-contest popularity-contest/participate boolean false
d-i pkgsel/include string vim curl net-tools bash-completion

### GRUB / 重启
d-i grub-installer/only_debian boolean true
d-i grub-installer/with_other_os boolean true
d-i grub-installer/bootdev string /dev/sda
d-i finish-install/reboot_in_progress note

### 安装后调整 ( root 密码登录 + 启用 SSH )
d-i preseed/late_command string \
    in-target sed -ri 's/^(#\s*)?PermitRootLogin\s+.*/PermitRootLogin yes/' /etc/ssh/sshd_config || true; \
    in-target sed -ri 's/^(#\s*)?PasswordAuthentication\s+.*/PasswordAuthentication yes/' /etc/ssh/sshd_config || true; \
    in-target systemctl enable ssh || true; \
    in-target hostnamectl hostname {hostname} || true;

"#,
        hostname = hostname,
        username = username
    )
}
