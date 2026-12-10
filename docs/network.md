# Networking

Three [modules](modules) put a program on the network. They're written in
Corfli itself, talk to the system directly (no library to install), and
work the same on Linux and Windows:

| module | for |
|---|---|
| `http` | web requests over `http://` and `https://`, a small web server, one-shot TCP requests |
| `sockets` | TCP and UDP connections and servers, DNS, and connections through SOCKS5, SOCKS4 and HTTP proxies |
| `protocols` | WebSocket, mail (SMTP), time (NTP), WHOIS, FTP, port checks |

```text
$ corfli add http
  added modules/http/  (http.cfl, example.cfl, tls.cfl, x509.cfl, big.cfl, chacha.cfl, aes.cfl, sha.cfl)
  added modules/sockets/  (http uses it)
```

Nothing in them stops the program when the network fails. What you get
back says whether it worked (`r.ok`, `s.open`) and, if not, why
(`r.error`, `s.error`).

## Web requests

```corfli-part
include modules/http

r := http_get("https://example.com/")
if r.ok {
    print(r.status, r.header("content-type"))
    print(r.body)
} else {
    print("didn't work: {r.error}")
}
```

| | |
|---|---|
| `http_get(url)` | fetches a link |
| `http_post(url, body)` | sends a form (`"name=noa&age=16"`); a third value names another kind: `"application/json"` |
| `http_download(url, path)` | fetches a link straight into a file; `true` if it worked |
| `url_encode(s)`, `url_decode(s)` | text made safe for a link, and back |
| `tcp_request(host, port, text)` | connects, sends the text, gives back everything the server says |

What comes back is a `Response`:

| | |
|---|---|
| `r.ok` | an answer came and its status is 200 to 299 |
| `r.status`, `r.reason` | `200` and `"OK"`, `404` and `"Not Found"`... |
| `r.body` | the answer as text |
| `r.data` | the answer as bytes (`byte[]`), for pictures and other files |
| `r.header(name)` | one of the answer's headers (`""` if it has none by that name) |
| `r.error` | why it didn't work (`""` if it did) |
| `r.url` | where the answer came from in the end, after redirects |

For anything else, fill in a `Request` and send it:

```corfli-part
q := Request(url = "https://example.com/api/items", method = "PUT", body = "{{\"name\": \"lamp\"}}")
q.set("Content-Type", "application/json")
q.set("Authorization", "Bearer abc123")
q.timeout = 5000
r := http_send(q)
```

`q.redirects` is how many redirects to follow (10; 0 for none),
`q.proxy` sends it through a proxy (`"socks5://127.0.0.1:1080"`,
`"http://user:password@proxy:8080"`), and `q.data` sends bytes instead of
text.

### https

`https://` links use TLS (1.3, and 1.2 for servers that don't have it),
written in Corfli (`tls.cfl` in the module).
The server's certificate is checked every time: that it's made for the
host in the link, that it's inside its dates, and that it's signed by an
authority the computer trusts (the system's list on Linux and on
Windows). When a check fails, the request fails, and `r.error` says which
one:

```text
the server's certificate can't be trusted: it expired on 2021-01-01
the server's certificate can't be trusted: it's made for example.org, not for localhost
```

Servers that only speak TLS 1.1 or older, or only old ciphers, are
refused, with an error that says so. Not checked: whether a certificate
was revoked. `q.verify =
false` turns the certificate checks off; that's only for a server of your
own with a self-made certificate.

## A web server

```corfli-part
include modules/http

server := http_listen(8080)
print("open http://localhost:8080/ in a browser")
while true {
    v := http_accept(server)
    if !v.ok {
        continue
    }
    if v.path == "/" {
        v.reply("<h1>hello {v.param("name")}</h1>")
    } else {
        v.reply("nothing at {v.path}", 404, "text/plain")
    }
}
```

`http_accept` gives the next request as a `Visit`: `v.method`, `v.path`,
`v.param(name)` (from the link's `?name=...` or a posted form),
`v.header(name)`, `v.body` and `v.ip`. `v.reply(text)` answers with a
page; a status and a content type can follow. `v.reply_bytes(bytes, 200,
"image/png")` answers with bytes and `v.redirect(link)` sends the visitor
on. The server speaks plain http; https servers aren't there yet.

## Sockets

```corfli-part
include modules/sockets

s := tcp_connect("example.com", 80)
if !s.open {
    print(s.error)
    exit(1)
}
s.send("GET / HTTP/1.0\r\nHost: example.com\r\n\r\n")
print(s.read_line())
s.close()
```

| | |
|---|---|
| `tcp_connect(host, port)` | a connection (a `Socket`); a third value is the timeout in milliseconds |
| `s.send(text)`, `s.send_bytes(bytes)` | sends; `false` if the connection broke |
| `s.read_line()` | one line, without its `\n` |
| `s.read()` | the bytes that came (waits for at least one) |
| `s.read_text()` | the same, as text |
| `s.read_exact(n)`, `s.read_all()` | exactly `n` bytes; everything until the other side closes |
| `s.ready(ms)` | is there something to read? Waits up to `ms` |
| `s.close()` | closes it |
| `s.open`, `s.ended`, `s.error` | still connected; the other side closed; what went wrong |
| `s.timeout` | how long a read or send may take, in milliseconds (15000; -1: no limit) |

A server takes connections on a port. Each one is a `Socket` of its own:

```corfli-part
server := tcp_listen(9000)
while true {
    client := server.accept()
    client.send("hello, {client.ip}\n")
    client.close()
}
```

To talk to many clients at once, give each to a [thread](threads)
(`thread serve(client)`), or set `s.tasks = true` and use
[tasks](tasks): other tasks then run while a socket waits.

UDP sends single packets, with no connection:

```corfli-part
u := udp_open(9000)
data := u.receive()
print(net_text(data), "from", u.from_ip)
u.reply(net_bytes("got it"))
```

`udp_open()` without a port takes any free one (for sending and getting
answers), and `u.send_to(host, port, bytes)` sends a packet.

Bytes and text: `net_bytes(text)` and `net_text(bytes)` go between them
(UTF-8), `base64_text` and `base64_bytes` do base64, and `save_bytes(path,
bytes)` and `load_bytes(path)` write and read a file's bytes as they are.

### Names and proxies

`dns_lookup("example.com")` gives a name's addresses, and
`dns_records("example.com", "MX")` other records: `A`, `AAAA`, `MX`, `TXT`,
`CNAME`, `NS`, `PTR`.

`socks.cfl`, in the sockets module, connects through a proxy and gives
back a `Socket` like any other:

```corfli-part
include modules/sockets/socks.cfl

s := socks5_connect("127.0.0.1", 1080, "example.com", 80)
s2 := socks5_connect("proxy.example", 1080, "example.com", 80, user = "me", password = "secret")
s3 := proxy_connect("http://127.0.0.1:8080", "example.com", 443)
```

`socks4_connect` and `http_proxy_connect` do the same for SOCKS4 and HTTP
proxies. The proxy looks the host name up, so the name doesn't go through
this computer's DNS.

Addresses are IPv4 for now.

## More protocols

```corfli-part
include modules/protocols

ws := ws_connect("wss://echo.websocket.org/")
ws.send("hello")
print(ws.read())
ws.close()

print(time_text(ntp_time()))
print(whois("example.com"))
print(port_open("example.com", 443))
```

| | |
|---|---|
| `ws_connect(url)` | a WebSocket (`ws://` or `wss://`): `ws.send(text)`, `ws.send_bytes(bytes)`, `ws.read()` for the next message as text, `ws.receive()` as bytes, `ws.close()` |
| `ws_accept(v)` | the server side: turns a `Visit` that asked for a WebSocket into one |
| `smtp_send(mail)` | sends a mail; gives back `""`, or why the server didn't take it |
| `ntp_time()` | the time from a time server, in seconds since 1970 (0: no answer) |
| `time_text(seconds)` | that as `"2026-03-01 14:05:09"` (UTC) |
| `whois(domain)` | who registered a domain, as text |
| `ftp_get(host, path)`, `ftp_list(host, path)` | a file's bytes, a folder's lines |
| `port_open(host, port)` | is something listening there? |

A mail:

```corfli-part
m := Mail(server = "smtp.example.com", user = "me@example.com", password = "app password")
m.sender = "me@example.com"
m.send_to = ["you@example.com"]
m.subject = "hi"
m.body = "sent from Corfli"
why := smtp_send(m)
if why != "" {
    print(why)
}
```

Port 587 (the default) starts plain and switches to TLS; port 465 uses TLS
from the start.

## Good to know

- A module is code in your project: read `modules/http/http.cfl` to see
  how a request is put together, and change what you like.
- Each module's `example.cfl` runs without the internet: it starts a
  server and a client in the same program.
- A program only gets what it calls. A plain TCP client is about 30 KB;
  one that fetches an `https://` link is about 200 KB, most of it the TLS
  and certificate code.
