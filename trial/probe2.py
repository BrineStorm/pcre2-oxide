"""probe2.py [--jobs=N] [--only=CATEGORY,...] [--messages] NAME=PROGRAM...

Compares greps with -P against the first program, the reference. The cases are
grouped in categories and every case runs in the C.UTF-8 and C locales. A
program agrees with the reference when its output and exit status are the
same. The text on standard error is counted apart. A case where the reference
runs out of time or stops on a signal is left out and counted apart.

A case of the expensive category can name its true result. When the reference
gives up there with status 2, a program that prints the true result agrees
too. Without programs the script prints the number of cases in each category.

--only keeps the named categories, --messages also lists the cases where only
the message differs, and --jobs sets the number of processes that run at once.
"""
import os, shutil, signal, subprocess, sys, tempfile
from concurrent.futures import ThreadPoolExecutor

LOCALES = ("C.UTF-8", "C")
TIMEOUT = 10  # Seconds for one process.
RARE = "rare_pcre2"
GROUPS = []


class F:
    """A file with this content. Its name takes the place of the object."""

    def __init__(self, content):
        self.content = content.encode() if isinstance(content, str) else content


def group(name, cases):
    """Add cases to a category. A case is (options, pattern, input), (options,
    pattern, input, true result) or ([arguments], input)."""
    for known, items in GROUPS:
        if known == name:
            items.extend(cases)
            return
    GROUPS.append((name, list(cases)))


# Sample inputs. Addresses and names are placeholders.
ACCESS = (
    '192.168.1.10 - - [15/Jan/2024:10:30:01 +0000] "GET /index.html HTTP/1.1" 200 1043 "-" "Mozilla/5.0 (X11; Linux x86_64)"\n'
    '10.0.0.5 - alice [15/Jan/2024:10:30:02 +0000] "POST /api/v1/login HTTP/1.1" 401 87 "https://example.com/login" "curl/8.5.0"\n'
    '203.0.113.77 - - [15/Jan/2024:10:30:05 +0000] "GET /images/logo.png HTTP/2.0" 304 0 "-" "Mozilla/5.0 (Windows NT 10.0; Win64; x64)"\n'
    '2001:db8::1 - bob [15/Jan/2024:10:31:44 +0000] "DELETE /api/v1/users/42 HTTP/1.1" 500 512 "-" "python-requests/2.31.0"\n'
    '256.300.1.1 - - [16/Jan/2024:00:00:00 +0000] "GET /a%20b?q=1&r=two HTTP/1.0" 404 153 "-" "-"\n'
)
SYSLOG = (
    "Jan 15 10:30:01 web01 sshd[1234]: Failed password for invalid user admin from 198.51.100.23 port 52144 ssh2\n"
    "Jan 15 10:30:07 web01 sshd[1234]: Accepted publickey for deploy from 10.0.0.8 port 40022 ssh2: RSA SHA256:abcDEF123\n"
    "Jan 15 10:31:00 web01 CRON[2201]: (root) CMD (/usr/local/bin/backup.sh --full)\n"
    "Jan 16 02:00:13 db02 kernel: [12345.678901] Out of memory: Killed process 4321 (java) total-vm:8123456kB\n"
    "Jan 16 02:00:14 db02 systemd[1]: postgresql.service: Main process exited, code=killed, status=9/KILL\n"
)
APPLOG = (
    "2024-01-15T10:30:01.123Z INFO  [main] com.example.App - Started in 2.345s (pid=4242)\n"
    '2024-01-15T10:30:02.001Z WARN  [worker-1] com.example.Cache - miss key="user:42" ttl=300\n'
    "2024-01-15T10:30:02.950Z ERROR [worker-2] com.example.Db - query failed: timeout after 30000ms\n"
    "java.sql.SQLTimeoutException: timeout\n"
    "\tat com.example.Db.query(Db.java:87)\n"
    "\tat com.example.App.main(App.java:15)\n"
    "2024-01-15T10:30:03.000Z DEBUG [worker-1] com.example.Cache - evicted 12 entries in 3ms\n"
    "2024-01-15 10:30:04,500 ERROR request_id=550e8400-e29b-41d4-a716-446655440000 status=503 path=/health\n"
)
CODE = (
    "#include <stdio.h>\n"
    '#include "util.h"\n'
    "\n"
    "// TODO: remove debug output\n"
    "int main(int argc, char **argv) {\n"
    '    const char *name = "world";   \n'
    '    printf("hello, %s\\n", name);\n'
    "\tif (argc > 1) return 0x1F;\n"
    "    return 0; /* done */\n"
    "}\n"
    "def parse_line(line, sep=','):\n"
    "    return [f.strip() for f in line.split(sep)]  # FIXME handle quotes\n"
    "function getUserName(id) { return users[id].name; }\n"
    "const MAX_RETRIES = 3;\n"
    "import os, sys\n"
)
JSON = (
    '{"name": "widget", "version": "1.2.3", "tags": ["a", "b"], "price": 9.99}\n'
    '{"name": "gadget \\"pro\\"", "version": "10.0.0-beta.1", "tags": [], "price": 120}\n'
    '{"id": 7, "email": "bob.smith@example.co.uk", "active": true, "note": null}\n'
)
CSV = (
    "id,name,email,amount\n"
    '1,"Smith, John",john@example.com,10.50\n'
    "2,Jane Doe,jane.doe@mail.example.org,-3\n"
    "3,,,\n"
    "4,\"O'Brien\",ob@x.io,1e3\n"
)
CONFIG = (
    "# database settings\n"
    "[database]\n"
    "host = db.internal.example.com\n"
    "port=5432\n"
    'user = "admin"\n'
    "password=\n"
    "; legacy\n"
    "[cache]\n"
    "ttl: 300\n"
    "enabled: true\n"
    "PATH=/usr/local/bin:/usr/bin:/bin\n"
    "export EDITOR=vim   # default editor\n"
)
TEXT = (
    "The quick brown fox jumps over the lazy dog.\n"
    "It was the the best of times, it was the worst of times.\n"
    "Hello, World! Hello world? HELLO WORLD\n"
    "Call 555-123-4567 or (555) 987-6543 before 5:30 PM on 2024-02-29.\n"
    "Visit https://www.example.com/path?x=1#top or http://test.org.\n"
    "A man, a plan, a canal: Panama\n"
    "colour color colouur\n"
)
HTML = (
    "<html><head><title>Test Page</title></head>\n"
    '<body class="main" id="top">\n'
    "<a href=\"https://example.com/a.html\">first</a> <a href='/b'>second</a>\n"
    '<img src="pic.jpg" alt="A picture"><br/>\n'
    "<!-- comment --><p>para <b>bold</b> and <i>italic</i></p>\n"
    "</body></html>\n"
)
PATHS = (
    "/usr/local/lib/python3.12/site-packages/foo.py\n"
    "C:\\Users\\Public\\Documents\\report.final.docx\n"
    "./relative/path/to/file.tar.gz\n"
    "~/notes.txt\n"
    "README\n"
)
NET = (
    "2: eth0: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 qdisc fq_codel state UP\n"
    "    link/ether 00:1a:2b:3c:4d:5e brd ff:ff:ff:ff:ff:ff\n"
    "    inet 192.168.1.10/24 brd 192.168.1.255 scope global eth0\n"
    "    inet6 fe80::21a:2bff:fe3c:4d5e/64 scope link\n"
    "64 bytes from 192.0.2.8: icmp_seq=1 ttl=117 time=12.3 ms\n"
    "64 bytes from 192.0.2.8: icmp_seq=2 ttl=117 time=9.87 ms\n"
    "MemTotal:       16314580 kB\n"
)
GIT = (
    "commit 3f2a1b4c5d6e7f8091a2b3c4d5e6f708192a3b4c\n"
    "Author: Jane Doe <jane@example.org>\n"
    "\n"
    "    Fix off-by-one in parser (#123)\n"
    "\n"
    "diff --git a/src/parse.c b/src/parse.c\n"
    "index 3f2a1b4..9c0d1e2 100644\n"
    "--- a/src/parse.c\n"
    "+++ b/src/parse.c\n"
    "@@ -10,7 +10,8 @@ int parse(void)\n"
    "-    for (i = 0; i <= n; i++)\n"
    "+    for (i = 0; i < n; i++)\n"
    "+        count++;\n"
    " context line\n"
)
MARKDOWN = (
    "# Title\n"
    "## Section one\n"
    "Some *emphasis*, **strong text** and `inline code`.\n"
    'See [the docs](https://example.com/docs) or [home](/index.html "Home").\n'
    "- item one\n"
    "- [ ] todo item\n"
    "- [x] done item\n"
    "1. first\n"
)
PASSWD = (
    "root:x:0:0:root:/root:/bin/bash\n"
    "daemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin\n"
    "alice:x:1000:1000:Alice Liddell,,,:/home/alice:/bin/zsh\n"
    "svc-backup:x:999:999::/var/lib/backup:/bin/false\n"
)
SHELL = (
    "#!/bin/bash\n"
    "set -euo pipefail\n"
    "NAME=${1:-world}\n"
    'echo "Hello, $NAME" >&2\n'
    'for f in *.txt; do wc -l "$f"; done\n'
    'if [[ -z "${HOME}" ]]; then exit 1; fi\n'
)
MAKEFILE = (
    "CC := gcc\n"
    "all: build test\n"
    "build: main.o util.o\n"
    "\t$(CC) -o app $^\n"
    ".PHONY: all clean\n"
    "clean:\n"
    "\trm -f *.o app\n"
)
DOCKER = (
    "FROM python:3.12-slim AS base\n"
    "RUN pip install --no-cache-dir flask==3.0.0\n"
    "COPY . /app\n"
    'cmd ["python", "app.py"]\n'
    "EXPOSE 8080/tcp\n"
)
CRON = (
    "# m h dom mon dow command\n"
    "*/5 * * * * /usr/bin/flock -n /tmp/job.lock /opt/job.sh\n"
    "0 2 * * 1-5 root /usr/local/bin/backup.sh\n"
    "@reboot /opt/start.sh\n"
    "30 4 1,15 * * /bin/true\n"
)
SQL = (
    "SELECT id, name FROM users WHERE age >= 18;\n"
    "insert into orders (id, total) values (1, 9.99);\n"
    "select * from Orders o join users u on o.uid = u.id\n"
    "UPDATE users SET name = 'O''Brien' WHERE id = 7;\n"
    "-- delete from users;\n"
)
NUMBERS = (
    "42\n-17\n3.14159\n1,234,567.89\n$19.99 and $5\n50% off, 7.5% tax\n1e10\n0x1F\n"
    "1st 2nd 3rd 4th\n.5\n007\n"
)
TOKENS = (
    "192.168.1.1\n256.1.1.1\n2024-02-29\n2024-13-01\n23:59\n24:00\n#fff\n#12345g\n"
    "550e8400-e29b-41d4-a716-446655440000\nuser_name\n9lives\nPassw0rd!\npassword\n"
    "alice@example.com\nnot an email\nMCMXCIV\nIIII\nlevel\nhello\n1.0.0-alpha+001\n"
    "01.2.3\ndGVzdA==\nmy-slug-123\n90210\n90210-1234\n00:1A:2b:3C:4d:5E\n1,234,567\n"
    "4111 1111 1111 1111\nexample.co.uk\n-1.5e-3\n\n"
)
FIELDS = "alpha beta gamma\none two\nx  y   z\nsingle\na b c d\n"
UNARY = "".join("1" * n + "\n" for n in range(1, 14))

# Patterns of logstash-patterns-core, composed as its %{NAME} references do.
MONTH = (
    r"\b(?:[Jj]an(?:uary|uar)?|[Ff]eb(?:ruary|ruar)?|[Mm](?:a|ä)?r(?:ch|z)?|[Aa]pr(?:il)?"
    r"|[Mm]a(?:y|i)?|[Jj]un(?:e|i)?|[Jj]ul(?:y|i)?|[Aa]ug(?:ust)?|[Ss]ep(?:tember)?"
    r"|[Oo](?:c|k)?t(?:ober)?|[Nn]ov(?:ember)?|[Dd]e(?:c|z)(?:ember)?)\b"
)
MONTHNUM = r"(?:0?[1-9]|1[0-2])"
MONTHDAY = r"(?:(?:0[1-9])|(?:[12][0-9])|(?:3[01])|[1-9])"
DAY = r"(?:Mon(?:day)?|Tue(?:sday)?|Wed(?:nesday)?|Thu(?:rsday)?|Fri(?:day)?|Sat(?:urday)?|Sun(?:day)?)"
YEAR = r"(?>\d\d){1,2}"
HOUR = r"(?:2[0123]|[01]?[0-9])"
MINUTE = r"(?:[0-5][0-9])"
SECOND = r"(?:(?:[0-5]?[0-9]|60)(?:[:.,][0-9]+)?)"
TIME = r"(?!<[0-9])" + HOUR + ":" + MINUTE + "(?::" + SECOND + ")(?![0-9])"
INT = r"(?:[+-]?(?:[0-9]+))"
ISO8601_TIMEZONE = "(?:Z|[+-]" + HOUR + "(?::?" + MINUTE + "))"
TIMESTAMP_ISO8601 = (
    YEAR + "-" + MONTHNUM + "-" + MONTHDAY + "[T ]" + HOUR + ":?" + MINUTE
    + "(?::?" + SECOND + ")?" + ISO8601_TIMEZONE + "?"
)
HTTPDATE = MONTHDAY + "/" + MONTH + "/" + YEAR + ":" + TIME + " " + INT
SYSLOGTIMESTAMP = MONTH + " +" + MONTHDAY + " " + TIME
BASE10NUM = r"(?<![0-9.+-])(?>[+-]?(?:(?:[0-9]+(?:\.[0-9]+)?)|(?:\.[0-9]+)))"
BASE16FLOAT = r"\b(?<![0-9A-Fa-f.])(?:[+-]?(?:0x)?(?:(?:[0-9A-Fa-f]+(?:\.[0-9A-Fa-f]*)?)|(?:\.[0-9A-Fa-f]+)))\b"
QUOTEDSTRING = (
    r"""(?>(?<!\\)(?>"(?>\\.|[^\\"]+)+"|""|(?>'(?>\\.|[^\\']+)+')|''|(?>`(?>\\.|[^\\`]+)+`)|``))"""
)
UUID = r"[A-Fa-f0-9]{8}-(?:[A-Fa-f0-9]{4}-){3}[A-Fa-f0-9]{12}"
URN = r"urn:[0-9A-Za-z][0-9A-Za-z-]{0,31}:(?:%[0-9a-fA-F]{2}|[0-9A-Za-z()+,.:=@;$_!*'/?#-])+"
MAC = (
    r"(?:(?:(?:[A-Fa-f0-9]{4}\.){2}[A-Fa-f0-9]{4})|(?:(?:[A-Fa-f0-9]{2}-){5}[A-Fa-f0-9]{2})"
    r"|(?:(?:[A-Fa-f0-9]{2}:){5}[A-Fa-f0-9]{2}))"
)
IPV4 = (
    r"(?<![0-9])(?:(?:[0-1]?[0-9]{1,2}|2[0-4][0-9]|25[0-5])[.](?:[0-1]?[0-9]{1,2}|2[0-4][0-9]|25[0-5])[.]"
    r"(?:[0-1]?[0-9]{1,2}|2[0-4][0-9]|25[0-5])[.](?:[0-1]?[0-9]{1,2}|2[0-4][0-9]|25[0-5]))(?![0-9])"
)
_H = "[0-9A-Fa-f]{1,4}"
_D = r"(25[0-5]|2[0-4]\d|1\d\d|[1-9]?\d)"
_V4 = "(" + _D + r"(\." + _D + "){3})"
IPV6 = (
    "(((_H:){7}(_H|:))|((_H:){6}(:_H|_V4|:))|((_H:){5}(((:_H){1,2})|:_V4|:))"
    "|((_H:){4}(((:_H){1,3})|((:_H)?:_V4)|:))|((_H:){3}(((:_H){1,4})|((:_H){0,2}:_V4)|:))"
    "|((_H:){2}(((:_H){1,5})|((:_H){0,3}:_V4)|:))|((_H:){1}(((:_H){1,6})|((:_H){0,4}:_V4)|:))"
    "|(:(((:_H){1,7})|((:_H){0,5}:_V4)|:)))(%.+)?"
).replace("_V4", _V4).replace("_H", _H)
HOSTNAME = r"\b(?:[0-9A-Za-z][0-9A-Za-z-]{0,62})(?:\.(?:[0-9A-Za-z][0-9A-Za-z-]{0,62}))*(\.?|\b)"
EMAILADDRESS = (
    r"[a-zA-Z0-9!#$%&'*+\-/=?^_`{|}~]{1,64}(?:\.[a-zA-Z0-9!#$%&'*+\-/=?^_`{|}~]{1,62}){0,63}@" + HOSTNAME
)
UNIXPATH = r"(/[[[:alnum:]]_%!$@:.,+~-]*)+"
WINPATH = r"(?>[A-Za-z]+:|\\)(?:\\[^\\?*]*)+"
TTY = r"(?:/dev/(pts|tty([pq])?)(\w+)?/?(?:[0-9]+))"
URIPATHPARAM = r"(?:/[A-Za-z0-9$.+!*'(){},~:;=@#%&_\-]*)+(?:\?[A-Za-z0-9$.+!*'|(){},~@#%&/=:;_?\-\[\]<>]*)?"
PROG = r"[\x21-\x5a\x5c\x5e-\x7e]+"
LOGLEVEL = (
    r"([Aa]lert|ALERT|[Tt]race|TRACE|[Dd]ebug|DEBUG|[Nn]otice|NOTICE|[Ii]nfo?(?:rmation)?|INFO?(?:RMATION)?"
    r"|[Ww]arn?(?:ing)?|WARN?(?:ING)?|[Ee]rr?(?:or)?|ERR?(?:OR)?|[Cc]rit?(?:ical)?|CRIT?(?:ICAL)?"
    r"|[Ff]atal|FATAL|[Ss]evere|SEVERE|EMERG(?:ENCY)?|[Ee]merg(?:ency)?)"
)
# The regular expression that semver.org suggests.
SEMVER = (
    r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-((?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)"
    r"(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*))?(?:\+([0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*))?"
)

# everyday. What people run grep -P for. Sources: the GNU grep manual, the grok
# patterns of logstash-patterns-core (Apache-2.0), the regular expression of
# semver.org, and the usual recipes that pull a field out of a line with -o,
# \K, lookaround and lazy repeats.
group("everyday", [
    # A web server access log.
    ("-o", r"^\S+", ACCESS),
    ("-o", r"\b\d{1,3}(?:\.\d{1,3}){3}\b", ACCESS),
    ("-o", IPV4, ACCESS),
    ("-o", r'"\K[A-Z]+(?= /)', ACCESS),
    ("-o", r'" \K[1-5]\d\d(?= )', ACCESS),
    ("-c", r'" [45]\d\d ', ACCESS),
    ("-o", r"\[\K[^\]]+(?=\])", ACCESS),
    ("-o", r"(?<=\[)\d{2}/\w{3}/\d{4}", ACCESS),
    ("", r'^(\S+) \S+ (\S+) \[([^\]]+)\] "(\w+) (\S+) ([^"]*)" (\d{3}) (\d+|-)', ACCESS),
    ("-v", r'"(?:GET|HEAD) ', ACCESS),
    ("-o", r"(?:GET|POST|DELETE) \K\S+", ACCESS),
    ("-o", r"\S+\.(?:png|jpe?g|gif|css|js)\b", ACCESS),
    ("-o", r'"[^"]*"$', ACCESS),
    ("-o", r'"\K[^"]+(?="$)', ACCESS),
    ("-n", r"\bHTTP/(?!1\.1)", ACCESS),
    ("-o", r'\d+(?= "[^"]*" "[^"]*"$)', ACCESS),
    ("-i", r"mozilla.*(?:linux|windows)", ACCESS),
    ("-o", r"(?i)\b(?:curl|python-requests)/[\d.]+", ACCESS),
    ("", r"^(?:\d{1,3}\.){3}\d{1,3} - (?!-)", ACCESS),
    ("-o", r"^[0-9a-fA-F:]+::[0-9a-fA-F]*(?= )", ACCESS),
    ("-o", r"\?\K[^ ]+", ACCESS),
    ("-o", r"[?&]\K\w+(?==)", ACCESS),
    ("-o", r"%[0-9A-Fa-f]{2}", ACCESS),
    ("-m1 -o", r":\K\d\d:\d\d:\d\d", ACCESS),
    ("-o", HTTPDATE, ACCESS),
    ("-o", URIPATHPARAM, ACCESS),
    ("-o", IPV6, ACCESS),
    ("-on", r"\b(?:alice|bob)\b", ACCESS),
    ("-o", r"\((?:[^();]+; )*\K[^();]+(?=\))", ACCESS),
    # System log.
    ("-o", r"^\w{3} +\d+ [\d:]+", SYSLOG),
    ("-o", r"sshd\[\K\d+(?=\])", SYSLOG),
    ("-o", r"Failed password for (?:invalid user )?\K\S+", SYSLOG),
    ("-o", r"from \K[\d.]+(?= port)", SYSLOG),
    ("-o", r"Accepted \w+ for \K\w+", SYSLOG),
    ("-o", r"\b\w+(?=\[\d+\]:)", SYSLOG),
    ("", r"^(?:\w{3} +\d+ [\d:]+) (\S+) (\w+)(?:\[(\d+)\])?: (.*)$", SYSLOG),
    ("-c", r"\bkernel: \[\s*\d+\.\d+\]", SYSLOG),
    ("-o", r"Killed process \K\d+ \(\w+\)", SYSLOG),
    ("-o", r"\d+(?=kB)", SYSLOG),
    ("-o", r"\b\w+\.service\b", SYSLOG),
    ("-o", r"(?<=status=)\d+/\w+", SYSLOG),
    ("-o", r"CMD \(\K.*(?=\)$)", SYSLOG),
    ("-v", r"^\w{3} 15 ", SYSLOG),
    ("-o", SYSLOGTIMESTAMP, SYSLOG),
    ("-w", r"db\d+", SYSLOG),
    ("-o", r"\b(?:[01]?\d|2[0-3]):[0-5]\d:[0-5]\d\b", SYSLOG),
    ("-o -m1", PROG, SYSLOG),
    # Application log with a stack trace.
    ("", r"^\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2}", APPLOG),
    ("-v", r"^\d{4}-\d{2}-\d{2}", APPLOG),
    ("-o", r"\b(?:ERROR|WARN|INFO|DEBUG)\b", APPLOG),
    ("-o", LOGLEVEL, APPLOG),
    ("-o", r"\b\d+(?:\.\d+)?(?=m?s\b)", APPLOG),
    ("-o", r'key="\K[^"]*', APPLOG),
    ("-o", r'\b\w+=(?:"[^"]*"|\S+)', APPLOG),
    ("-n", r"^\s+at [\w.$]+\([\w.]+:\d+\)$", APPLOG),
    ("-o", r"\b[\w.]+(?:Exception|Error)\b", APPLOG),
    ("-o", UUID, APPLOG),
    ("-o", TIMESTAMP_ISO8601, APPLOG),
    ("-c", r"(?i)\b(?:error|exception|fail(?:ed|ure)?)\b", APPLOG),
    ("", r"^(?!.*DEBUG).*worker-1", APPLOG),
    ("-o", r"\.\K\d{3}(?=Z)", APPLOG),
    ("-A1", r"ERROR \[", APPLOG),
    ("-B1", r"^java\.", APPLOG),
    ("-o", r"com(?:\.\w+)+", APPLOG),
    ("-on", r"\b\d{5,}\b", APPLOG),
    ("-x", r"\tat .*", APPLOG),
    # Source code.
    ("-n", r"\bTODO\b|\bFIXME\b", CODE),
    ("-o", r'^#include\s*[<"]\K[^>"]+', CODE),
    ("-n", r"\s+$", CODE),
    ("", r"\t", CODE),
    ("-o", r"\b0[xX][0-9a-fA-F]+\b", CODE),
    ("-o", r'"(?:[^"\\]|\\.)*"', CODE),
    ("-o", r"/\*.*?\*/", CODE),
    ("-o", r"//.*$", CODE),
    ("-o", r"#\s*\K(?:TODO|FIXME).*", CODE),
    ("-o", r"\bdef\s+\K\w+(?=\()", CODE),
    ("-o", r"\b[a-z]+(?:[A-Z][a-z]+)+\b", CODE),
    ("-o", r"\b[A-Z][A-Z0-9]*(?:_[A-Z0-9]+)+\b", CODE),
    ("-o", r"\b[a-z]+(?:_[a-z]+)+\b", CODE),
    ("", r"^\s*(?:import|from)\s+\w+", CODE),
    ("-o", r"\bprintf\s*\(\K[^)]*", CODE),
    ("-o", r"\breturn\s+\K[^;]+(?=;)", CODE),
    ("-c", r"^\s*$", CODE),
    ("-v", r"^\s*(?://|#|$)", CODE),
    ("-n", r"^.{41,}$", CODE),
    ("-o", r"\(\K[^()]*(?=\))", CODE),
    ("-o", r"\[[^\]]*\]", CODE),
    ("-o", r"%[sd]|\\n", CODE),
    ("-o", r"\b\w+(?=\s*=[^=])", CODE),
    ("-w", r"main", CODE),
    ("-o", BASE16FLOAT, CODE),
    ("-o", QUOTEDSTRING, CODE),
    # JSON lines.
    ("-o", r'"version":\s*"\K[^"]+', JSON),
    ("-o", r'"name":\s*"\K(?:[^"\\]|\\.)*', JSON),
    ("-o", r'"\K\w+(?="\s*:)', JSON),
    ("-c", r'"tags":\s*\[\s*\]', JSON),
    ("-o", r":\s*\K(?:true|false|null)\b", JSON),
    ("-o", r"\bv?\d+\.\d+\.\d+(?:-[\w.]+)?\b", JSON),
    ("", r'"active":\s*true', JSON),
    ("-o", r'(?<="id": )\d+', JSON),
    ("-o", EMAILADDRESS, JSON),
    # CSV.
    ("-o", r"^(?:[^,]*,){2}\K[^,]*", CSV),
    ("-o", r'(?:^|,)\K(?:"[^"]*"|[^,]*)', CSV),
    ("", r"^\d+,,", CSV),
    ("-v", r"^[^,]*(?:,[^,]*){3}$", CSV),
    ("-o", r"[\w.+-]+@[\w-]+(?:\.[\w-]+)+", CSV),
    ("-o", r",\K-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?$", CSV),
    ("-c", r'"[^"]*,[^"]*"', CSV),
    ("-x", r"\d+,.*,.*,.*", CSV),
    # Configuration files.
    ("-v", r"^\s*(?:[#;]|$)", CONFIG),
    ("-o", r"^\[\K[^\]]+(?=\])", CONFIG),
    ("-o", r"^\w+(?=\s*=)", CONFIG),
    ("-o", r"^\s*\K[\w-]+(?=:)", CONFIG),
    ("-o", r"=\s*\K\S.*", CONFIG),
    ("", r"^[^=]+=\s*$", CONFIG),
    ("-o", r'=\s*"\K[^"]*(?=")', CONFIG),
    ("-o", r"(?<=[=:])/[^:]*", CONFIG),
    ("-o", r"\s+#.*$", CONFIG),
    ("-i", r"^(?:ttl|TIMEOUT)\b", CONFIG),
    ("-c", r"^(?!\s*[#;\[]).+", CONFIG),
    ("-o", HOSTNAME, CONFIG),
    # Prose.
    ("-o", r"\b(\w+)\s+\1\b", TEXT),
    ("-o", r"\b[A-Z][a-z]+\b", TEXT),
    ("-oi", r"hello,? world[!?]?", TEXT),
    ("-o", r"\b\d{3}[-.]\d{3}[-.]\d{4}\b", TEXT),
    ("-o", r"\(\d{3}\)\s*\d{3}-\d{4}", TEXT),
    ("-o", r"\b\d{1,2}:\d{2}\s*[AP]M\b", TEXT),
    ("-o", r"\b\d{4}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12]\d|3[01])\b", TEXT),
    ("-o", r'https?://[^\s"<>]+', TEXT),
    ("-o", r"https?://\K[^/\s?#]+", TEXT),
    ("-o", r"\?\K[^#\s]+", TEXT),
    ("-w", r"colou?r", TEXT),
    ("-o", r"\bcolou*r\b", TEXT),
    ("-c", r"\bthe\b", TEXT),
    ("-oi", r"\bthe\b", TEXT),
    ("-o", r"\b\w{6,}\b", TEXT),
    ("-o", r"\b\w+(?=[.!?](?:\s|$))", TEXT),
    ("-o", r"^\W*\K\w+", TEXT),
    ("-o", r"\w+(?=\W*$)", TEXT),
    ("-o", r"[^.!?]+[.!?]", TEXT),
    ("", r"^(?=.*\bfox\b)(?=.*\bdog\b)", TEXT),
    ("", r"^(?!.*\b[Hh]ello\b)", TEXT),
    ("-oi", r"\b[aeiou]\w*", TEXT),
    ("-o", r"\b(\w)\w*\1\b", TEXT),
    ("-o", r"(?i)\b(?:a|an|the)\s+\K\w+", TEXT),
    ("-o", r"\b[A-Z]{2,}\b", TEXT),
    ("-o", r"\d+(?=:\d\d)", TEXT),
    ("-o", r",\s*\K[^,:]+(?=[,:])", TEXT),
    ("-x", r"[A-Za-z ,:]+", TEXT),
    ("-o", r"\b\w+\b(?=\s+world)", TEXT),
    ("-o", r"(\w)\1", TEXT),
    ("-o", r"\b(?:(?!the\b)\w)+\b(?= of)", TEXT),
    # HTML.
    ("-o", r"(?<=<title>).*?(?=</title>)", HTML),
    ("-o", r"<title>\K[^<]+", HTML),
    ("-o", r"""href=["']\K[^"']+""", HTML),
    ("-o", r"<(\w+)[^>]*>[^<]*</\1>", HTML),
    ("-o", r"<!--.*?-->", HTML),
    ("-o", r"</?\K\w+", HTML),
    ("-o", r'\b\w+="[^"]*"', HTML),
    ("-o", r'<img[^>]*\balt="\K[^"]*', HTML),
    ("-o", r"<[^/!][^>]*/>", HTML),
    ("-o", r"(?<=>)[^<>]+(?=<)", HTML),
    ("-c", r"<(?!/)", HTML),
    ("-io", r"<B>.*?</B>", HTML),
    # File names.
    ("-o", r"[^/\\]+$", PATHS),
    ("-o", r".*(?=/)", PATHS),
    ("-o", r"\.\K[^./\\]+$", PATHS),
    ("", r"^(?:/|[A-Za-z]:\\)", PATHS),
    ("-v", r"\.", PATHS),
    ("-o", r"^[A-Za-z]:\\(?:[^\\]+\\)*", PATHS),
    ("-o", UNIXPATH, PATHS),
    ("-o", WINPATH, PATHS),
    ("-o", r"\.(?:tar\.)?gz$", PATHS),
    ("-o", r"(?<=/)[^/]+(?=/[^/]*$)", PATHS),
    ("-c", r"^~|^\./", PATHS),
    # Network tools.
    ("-o", r"inet \K[\d.]+", NET),
    ("-o", MAC, NET),
    ("-o", r"time=\K[\d.]+", NET),
    ("-o", r"<\K[A-Z_,]+(?=>)", NET),
    ("-o", r"/\K\d+(?= )", NET),
    ("-o", r"MemTotal:\s+\K\d+", NET),
    ("-o", r"icmp_seq=\K\d+|ttl=\K\d+", NET),
    ("-c", r"\bttl=1[01]\d\b", NET),
    ("", r"^\s+inet6?\s", NET),
    ("-o", IPV6, NET),
    ("-o", BASE10NUM, NET),
    # Version control output.
    ("-o", r"^commit \K[0-9a-f]{40}$", GIT),
    ("-o", r"^Author: .*<\K[^>]+", GIT),
    ("", r"^@@ -\d+(?:,\d+)? \+\d+(?:,\d+)? @@", GIT),
    ("-c", r"^[+-](?![+-])", GIT),
    ("-o", r"\b[0-9a-f]{7,40}\b", GIT),
    ("-v", r"^[-+@ ]|^$", GIT),
    # Markdown.
    ("-o", r"\[([^\]]+)\]\(([^)]+)\)", MARKDOWN),
    ("-o", r"^#{1,6}\s+\K.*", MARKDOWN),
    ("-o", r"\*\*[^*]+\*\*", MARKDOWN),
    ("-o", r"`[^`]+`", MARKDOWN),
    ("-o", r"^\s*[-*] \[[ x]\] \K.*", MARKDOWN),
    ("-o", r"\]\(\K[^)\s]+", MARKDOWN),
    ("-o", r"(?<!\*)\*[^*]+\*(?!\*)", MARKDOWN),
    ("", r"^\d+\.\s", MARKDOWN),
    # Account database.
    ("-o", r"^[^:]+(?=:)", PASSWD),
    ("-o", r"^(?:[^:]*:){2}\K\d+", PASSWD),
    ("-o", r"[^:]+$", PASSWD),
    ("", r"^[^:]+:[^:]*:0:", PASSWD),
    ("-v", r"(?:nologin|false)$", PASSWD),
    ("-o", r"^(?:[^:]*:){4}\K[^:,]+", PASSWD),
    ("-o", r"^\w+(?=:x:\d{4,}:)", PASSWD),
    # Scripts and build files.
    ("-o", r"\$\{?\K\w+", SHELL),
    ("", r"^#!.*\b(?:ba)?sh\b", SHELL),
    ("-o", r'"[^"$]*\$\w+[^"]*"', SHELL),
    ("-o", r"\bfor\s+\K\w+(?=\s+in\b)", SHELL),
    ("-o", r"\$\{\w+:-\K[^}]*", SHELL),
    ("-o", r"^[\w.-]+(?=:(?!=))", MAKEFILE),
    ("-o", r"^\t\K.*", MAKEFILE),
    ("-io", r"^(?:run|cmd)\s+\K.*", DOCKER),
    ("-o", r"(?i)\bAS\s+\K\w+", DOCKER),
    ("", r"^(?:[\d*/,-]+\s+){5}\S", CRON),
    ("-o", r"^@\w+", CRON),
    ("-o", r"^\S+\s+\K\d+(?=\s)", CRON),
    # SQL.
    ("-io", r"\bfrom\s+\K\w+", SQL),
    ("-i", r"^\s*select\b.*\bwhere\b", SQL),
    ("-ic", r"\b(?:insert|update|delete)\b", SQL),
    ("-o", r"'(?:[^']|'')*'", SQL),
    ("-v", r"^\s*--", SQL),
    ("-io", r"\bjoin\s+\w+\s+\w+\s+on\s+\K\S+\s*=\s*\S+", SQL),
    ("-o", r"\bvalues\s*\(\K[^)]*", SQL),
    # Numbers.
    ("-x", r"-?\d+", NUMBERS),
    ("-x", r"[-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?", NUMBERS),
    ("-o", r"\$\d+(?:\.\d{2})?", NUMBERS),
    ("-o", r"\d+(?:\.\d+)?(?=%)", NUMBERS),
    ("-o", r"\b\d+(?:st|nd|rd|th)\b", NUMBERS),
    ("-x", r"\d{1,3}(?:,\d{3})*(?:\.\d+)?", NUMBERS),
    ("", r"^0[0-7]+$", NUMBERS),
    ("-o", BASE10NUM, NUMBERS),
    # Whole-line checks of a token.
    ("-x", r"(?:(?:25[0-5]|2[0-4]\d|1?\d?\d)\.){3}(?:25[0-5]|2[0-4]\d|1?\d?\d)", TOKENS),
    ("-x", r"\d{4}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12]\d|3[01])", TOKENS),
    ("-x", r"(?:[01]\d|2[0-3]):[0-5]\d(?::[0-5]\d)?", TOKENS),
    ("-x", r"#(?:[0-9a-fA-F]{3}){1,2}", TOKENS),
    ("-xi", UUID, TOKENS),
    ("-x", r"[a-z_][a-z0-9_-]{2,15}", TOKENS),
    ("-x", r"(?=.*[A-Z])(?=.*[a-z])(?=.*\d)(?=.*[^\w\s]).{8,}", TOKENS),
    ("-x", r"[\w.+-]+@(?:[\w-]+\.)+[A-Za-z]{2,}", TOKENS),
    ("-x", r"M{0,3}(CM|CD|D?C{0,3})(XC|XL|L?X{0,3})(IX|IV|V?I{0,3})", TOKENS),
    ("-x", r"(.)(.).\2\1", TOKENS),
    ("-x", r"(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?", TOKENS),
    ("-x", r"[a-z0-9]+(?:-[a-z0-9]+)*", TOKENS),
    ("-x", r"\d{5}(?:-\d{4})?", TOKENS),
    ("-x", MAC, TOKENS),
    ("-x", r"(?:\d[ -]?){13,16}", TOKENS),
    ("-x", r"(?:[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,}", TOKENS),
    ("-x", SEMVER, TOKENS),
    ("-xv", r"1?|(11+?)\1+", UNARY),
    # Fields separated by blanks.
    ("", r"^\S+(?:\s+\S+){2}$", FIELDS),
    ("-o", r"^\S+\s+\K\S+", FIELDS),
    ("-o", r"\S+$", FIELDS),
    ("-c", r"^\S+$", FIELDS),
    ("", r"\s{2,}", FIELDS),
    ("-o", r"(?<=\s)\S+(?=\s)", FIELDS),
    ("-o", r"\S+(?=\s+\S+$)", FIELDS),
    # One-liners for odd bytes and characters.
    ("-n", r"[^\x00-\x7F]", "plain ascii\ncafé au lait\nnaïve\n100% ok\n"),
    ("-c", r"[\x80-\xFF]", "plain ascii\ncafé au lait\nnaïve\n100% ok\n"),
    ("-o", r"[^\x00-\x7F]+", "日本語 text ελληνικά\n"),
    ("-c", r"\r$", "unix line\ndos line\r\nanother dos\r\nlast\n"),
    ("-v", r"\r$", "unix line\ndos line\r\nanother dos\r\nlast\n"),
    ("", r"^\xEF\xBB\xBF", b"\xef\xbb\xbfwith bom\nwithout\n"),
    ("-c", r"^\x{FEFF}", b"\xef\xbb\xbfwith bom\nwithout\n"),
    ("-n", r"\xA0", "a\u00a0b\nplain\n"),
    ("-n", r"[\x00-\x08\x0B\x0C\x0E-\x1F\x7F]", "ok\nbell\x07here\nesc\x1b[0m\ntab\tfine\n"),
    ("-n", r"^\t+ +| +\t", "\t  mixed\n    spaces\n\ttab\n  \tbad\n"),
    ("-o", r"\x1b\[[0-9;]*m", "plain\n\x1b[31mred\x1b[0m text\n"),
    ("-c", r"\e\[[\d;]*[A-Za-z]", "plain\n\x1b[31mred\x1b[0m text\n\x1b[2Kcleared\n"),
    # More extraction recipes.
    ("-o", r"\b\w+'\w+\b", "don't stop, it's John's\n"),
    ("-o", r"(?<!\w)[@#]\w+", "ping @alice and #ops, mail a@b.c\n"),
    ("-o", r"\b(?:\d{1,3}\.){3}\d{1,3}:\d{1,5}\b", "listen 0.0.0.0:8080 and 127.0.0.1:53\n"),
    ("-o", r"\bv?\d+(?:\.\d+){1,3}\b", "upgraded from v1.2 to 1.10.3.4, not 5\n"),
    ("-o", r"(?<=BEGIN ).*?(?= END)", "x BEGIN one END y BEGIN two END\n"),
    ("-o", r'(?<=")[^"]*(?=")', 'say "hi" and "bye"\n'),
    ("-o", r".*\K\d+", "a1b22c333\n"),
    ("-o", r"^\D*\K\d+", "abc 123 def 456\nno digits\n"),
    ("-o", URN, "id urn:isbn:0451450523 and urn:uuid:6e8bc430-9c3a-11d9-9669-0800200c9a66.\n"),
    ("-o", TTY, "login on /dev/pts/3 and /dev/ttyS0 and /dev/tty1\n"),
    ("-o", DAY + ", " + MONTHDAY + " " + MONTH + " " + YEAR, "Date: Mon, 15 Jan 2024 10:30:01 +0000\nDate: Tuesday, 3 March 99 x\n"),
    ("-o", r"\b\d+h(?:\s?\d+m)?\b", "took 2h 30m, then 1h and 45m\n"),
])

WORDS = "cat\ncart\ncut\nc.t\nCat\nconcatenate\nbat\nrat\nat\ncaat\nct\n"

# perl_syntax, the core. After perlre ("The Basics", "Metacharacters",
# "Quantifiers", "Escape sequences", "Character Classes and other Special
# Escapes", "Assertions"), perlrecharclass, perlrebackslash and the examples of
# perlrequick. One class case comes from the Oniguruma syntax reference, where
# the same text means a set intersection.
group("perl_syntax", [
    # Literals, the dot and escaped metacharacters.
    ("", r"cat", WORDS),
    ("-x", r"c.t", WORDS),
    ("-x", r"c\.t", WORDS),
    ("-o", r"blur\\fl", "blur\\fl\nblurfl\n"),
    ("-c", r"this\|that", "this|that\nthis\nthat\n"),
    ("-o", r"\(a\)\[b\]\{c\}", "x(a)[b]{c}y\n(a)[b]c\n"),
    ("-o", r"\^\$\*\+\?", "^$*+?\n^$\n"),
    ("-o", r"1\+1=2", "1+1=2\n11=2\n"),
    ("-c", r"a\/b\-c\#d", "a/b-c#d\nabcd\n"),
    ("-o", r"\<b\>", "<b> b\n"),
    ("-o", r"\ \,\;\:\!\=\&\%\~\@\`", "a ,;:!=&%~@`b\n"),
    ("-o", r"\_\"\'", "a_\"'b\n"),
    ("", r"]", "a]b\nab\n"),
    ("", r"}", "a}b\nab\n"),
    ("-c", r"a{", "a{\na\n"),
    ("-o", r"a{x}", "a{x}\nax\n"),
    ("-o", r"x{2}y}", "xxy}\nxy}\n"),
    ("-o", r"a{1,2", "a{1,2\naa\n"),
    ("-o", r"a{,}", "a{,}\naaa\n"),
    # Alternation.
    ("-o", r"fee|fie|foe|fum", "feed field Defoe fume\n"),
    ("-o", r"\b(fee|fie|foe|fum)\b", "fee feed fie field\n"),
    ("-o", r"th(is|at) thing", "this thing and that thing, the thing\n"),
    ("-o", r"foo|foot", "barefoot\n"),
    ("-o", r"foot|foo", "barefoot\n"),
    ("-x", r"a|ab|abc", "abc\nab\na\nb\n"),
    ("-o", r"house(cat|)", "housecat house\n"),
    ("-o", r"(19|20|)\d\d", "1999 2024 76 3\n"),
    ("-c", r"a||b", "x\na\n"),
    ("-o", r"(a|b|)+c", "abc c bac\n"),
    # Quantifiers.
    ("-o", r"ab*c", "ac abc abbbc adc\n"),
    ("-o", r"ab+c", "ac abc abbbc\n"),
    ("-o", r"ab?c", "ac abc abbc\n"),
    ("-o", r"a{3}", "aa aaa aaaaaaa\n"),
    ("-o", r"a{2,}", "a aa aaaaa\n"),
    ("-o", r"a{,2}b", "b ab aab aaab\n"),
    ("-o", r"a{2,3}", "a aa aaa aaaa aaaaa\n"),
    ("-o", r"x{0}y", "xy y\n"),
    ("-o", r"a{1, 3}", "a{1, 3} aaa\n"),
    ("-o", r"a{ 2 }", "aa a{ 2 }\n"),
    ("-o", r"\d{2,4}", "1 12 123 12345 1234567\n"),
    ("-o", r"(ab){2}", "ab abab ababab\n"),
    ("-o", r"[abc]{2}\d?", "ab1 c bc9 aa\n"),
    ("-o", r"ab??", "ab a\n"),
    ("-o", r"a{2,3}?", "aaaaa\n"),
    ("-o", r"a{2,}?b", "aaab ab\n"),
    ("-o", r"\d+?", "123\n"),
    ("-o", r"<.+>", "<a><b>\n"),
    ("-o", r"<.+?>", "<a><b>\n"),
    ("-c", r"a++a", "aaaa\n"),
    ("-o", r"a++b", "aaab ab b\n"),
    ("-o", r"a*+b", "aaab b\n"),
    ("-o", r"a?+a", "aa a\n"),
    ("-o", r"a{2,3}+a", "aaaa aaa\n"),
    ("-o", r'"(?:[^"\\]++|\\.)*+"', 'say "a \\" b" and "c"\n'),
    ("-o", r"(.*)(\d+)$", "I have 2 numbers: 53147\n"),
    ("-o", r"(.*?)(\d+)", "I have 2 numbers: 53147\n"),
    ("-o", r"\D*(?=\d)(?!123)", "ABC123\nABC445\n"),
    ("-o", r"foo(.*?)bar", "The food is under the bar in the barn.\n"),
    ("-o", r"foo(.*)bar", "The food is under the bar in the barn.\n"),
    ("-oi", r"\b(foo)\s+(\w+)", "Food is on the foo table.\n"),
    # Escape sequences.
    ("-c", r"a\tb", "a\tb\na b\n"),
    ("-c", r"a\rb", "a\rb\nab\n"),
    ("-c", r"a\fb", "a\fb\nafb\n"),
    ("-c", r"a\ab", "a\ab\naab\n"),
    ("-c", r"a\eb", "a\x1bb\naeb\n"),
    ("-c", r"\cKx", "\x0bx\nKx\n"),
    ("-c", r"\cAx|\c[y", "\x01x\n\x1by\ncAx\n"),
    ("-o", r"\x41\x{42}\103\o{104}", "ABCD abcd\n"),
    ("-o", r"\x4a", "J j\n"),
    ("-o", r"[\101-\103]+", "ABCD\n"),
    ("-a -c", r"a\0b", b"a\0b\nab\n"),
    ("-o", r"\Qa.b\E", "a.b axb\n"),
    ("-o", r"\Q(1+1)*[x]\E", "(1+1)*[x] 11x\n"),
    ("-o", r"a\Q.\E+", "a... a.b\n"),
    ("-o", r"\Qa.b", "a.b axb\n"),
    ("-o", r"a\Eb", "ab\n"),
    # Bracketed character classes.
    ("-x", r"[bcr]at", WORDS),
    ("-x", r"[^bc]at", WORDS),
    ("-o", r"[yY][eE][sS]", "yes Yes YES no\n"),
    ("-o", r"item[0-9]", "item0 item9 itemA\n"),
    ("-o", r"[0-9a-fA-F]+", "0x1F deadBEEF xyz\n"),
    ("-o", r"[-az]+", "a-z b\n"),
    ("-o", r"[az-]+", "za- b\n"),
    ("-o", r"[a\-z]+", "-az b\n"),
    ("-o", r"[]abc]+", "a]b[c\n"),
    ("-o", r"[^]abc]+", "a]b[c d\n"),
    ("-o", r"[\]]+", "a]]b\n"),
    ("-o", r"[\\]+", "a\\\\b\n"),
    ("-o", r"[\^a]+", "^a^ b\n"),
    ("-o", r"[a^]+", "a^a b\n"),
    ("-o", r"[.]+", "a..b\n"),
    ("-o", r"[*+?{}()|$]+", "a*+?{}()|$b\n"),
    ("-o", r"[\w-]+", "foo-bar baz_1 !\n"),
    ("-o", r"[\d.]+", "v1.2.3-rc\n"),
    ("-o", r"[\s\S]+", "a b\n"),
    ("-c", r"[\b]", "a\x08b\nab\n"),
    ("-o", r"[\x41-\x5A]+", "abcDEFghi\n"),
    ("-o", r"[a-c-e]+", "abc-de\n"),
    ("-o", r"[--/]+", "a-./b\n"),
    ("-o", r"[!--]+", "!\"#,-. a\n"),
    ("-o", r"[[]+", "a[[b\n"),
    ("-o", r"[a[]+", "a[b]\n"),
    ("-o", r"[][]+", "a[]b\n"),
    ("-o", r"[^][]+", "[ab]\n"),
    ("-o", r"[\Qa-c\E]+", "abc a-c\n"),
    ("-o", r"[a-z&&[^b]]+", "abc &[^]]\n"),
    ("-o", r"[[:alpha:]]+", "abc123DEF_\n"),
    ("-o", r"[[:digit:][:upper:]]+", "abc123DEF_\n"),
    ("-o", r"[[:^digit:]]+", "abc123DEF\n"),
    ("-o", r"[[:space:]]+x", "a \t x\n"),
    ("-o", r"[[:punct:]]+", "a,b;c!? d\n"),
    ("-o", r"[[:xdigit:]]+", "0x1fG\n"),
    ("-o", r"[[:word:]]+", "foo_bar-baz\n"),
    ("-o", r"[[:blank:]]+x", "a \tx\n"),
    ("-c", r"[[:cntrl:]]", "a\x01b\nab\n"),
    ("-o", r"[[:print:]]+", "ab c\x01d\n"),
    ("-o", r"[[:graph:]]+", "ab c\n"),
    ("-o", r"[[:lower:]]+|[[:upper:]]+", "abCDef\n"),
    ("-o", r"[[:alnum:]_]+", "a1_b-c2\n"),
    ("-o", r"[[:ascii:]]+", "abc\n"),
    ("-o", r"[a[:digit:]b]+", "ab12c\n"),
    ("-o", r"[^[:alnum:][:space:]]+", "a, b; (c)\n"),
    # Character types.
    ("-o", r"\d\d:\d\d:\d\d", "at 12:34:56 or 1:2:3\n"),
    ("-o", r"\w\W\w", "a-b cd e!f\n"),
    ("-o", r"\D+", "abc123def\n"),
    ("-o", r"\S+", " a  bc \t d\n"),
    ("-o", r"\s+x", "a \t\x0b\x0c\rx\n"),
    ("-o", r"\h+x", "a \tx\n"),
    ("-o", r"\H+", "a b\tc\n"),
    ("-c", r"a\vb", "a\x0bb\na\x0cb\navb\n"),
    ("-o", r"\V+", "ab\x0bcd\n"),
    ("-o", r"\N+", "abc\n"),
    ("-c", r"^\N{3}$", "abc\nab\n"),
    ("-c", r"a\Rb", "a\rb\na\x0bb\naRb\n"),
    # Anchors and simple assertions.
    ("", r"^abc", "abc\nxabc\n"),
    ("", r"abc$", "abc\nabcx\n"),
    ("-c", r"^$", "\na\n\n"),
    ("-o", r"^.", "abc\n"),
    ("-o", r".$", "abc\n"),
    ("-o", r"\Aa", "aaa\n"),
    ("-o", r"a\z", "aaa\n"),
    ("-o", r"\bis\b", "this is his island\n"),
    ("-o", r"\Bis", "this is his island\n"),
    ("-o", r"is\B", "this is island\n"),
    ("-o", r"\b\w", "ab cd-ef\n"),
    ("-o", r"\w\b", "ab cd-ef\n"),
    ("-o", r"\B\w\B", "abc de f\n"),
    ("-o", r"\G\d", "123a45\n"),
    ("-o", r"\G\w\w", "abcdef g\n"),
    ("-c", r"a^b", "a^b\nab\n"),
    ("-c", r"a$b", "a$b\nab\n"),
    ("-o", r"^a|b$", "ab ab\n"),
    ("-o", r"(^a|b)c", "ac bc xac\n"),
    ("-o", r"(?<=a)b|a", "abab\n"),
    ("-c", r"^^a$$", "a\nb\n"),
])

# perl_syntax, the extensions. Groups, backreferences, modifiers, lookaround and
# the other "Extended Patterns" of perlre, with its sections "Capture groups",
# "Backtracking", "Repeated Patterns Matching a Zero-length Substring" and
# "PCRE/Python Support". Two cases come from the public uutils/grep issue 182.
group("perl_syntax", [
    # Capture groups and backreferences.
    ("-o", r"(.)\g1", "hello aardvark\n"),
    ("-o", r"(.)\g{1}", "moon noon\n"),
    ("-o", r"(?<char>.)\k<char>", "aabcc\n"),
    ("-o", r"(?'char'.)\g1", "xx yz\n"),
    ("-o", r"(?<c>.)\k'c'", "llama\n"),
    ("-o", r"(?<c>.)\k{c}", "eel\n"),
    ("-o", r"(?<c>.)\g{c}", "book\n"),
    ("-o", r"(?P<c>.)(?P=c)", "tree\n"),
    ("-o", r"(a)(b)\g{-1}\g{-2}", "abba abab\n"),
    ("-o", r"(Y)((X)\g{-1}\g{-3})", "YXXY YXYX\n"),
    ("-o", r"(.)(.)\g-1\g-2", "abba\n"),
    ("-c", r"a(x)*b\g1a", "aba\naxbxa\n"),
    ("-c", r"a(x*)b\g1a", "aba\naxbxa\n"),
    ("-x", r"(?:a\g1?b([cC]))+", "abCaCbc\nabcaCbc\n"),
    ("-c", r"(.)(.)(.)(.)(.)(.)(.)(.)(.)(.)\g10", "abcdefghijj\nabcdefghija\n"),
    ("-c", r"(.)(.)(.)(.)(.)(.)(.)(.)(.)\10", "abcdefghi\x08\nabcdefghia\n"),
    ("-c", r"((.)(.)(.)(.)(.)(.)(.)(.)(.))\10", "abcdefghii\nabcdefghia\n"),
    ("-c", r"((.)(.)(.)(.)(.)(.)(.)(.)(.))\010", "abcdefghi\x08\nabcdefghii\n"),
    ("-c", r"(.)\g{1}0", "aa0\naa\x08\n"),
    ("-c", r"(.)\10", "aa0\na\x08\n"),
    ("-o", r"(a|b)\1", "aa bb ab ba\n"),
    ("-o", r"((a)|(b))\3", "aa bb\n"),
    ("-o", r"(a)|b\1", "a b ba\n"),
    ("-o", r"((?i)blah)\s+\g1", "BLAH BLAH\nBlah Blah\nblah BLAH\n"),
    ("-o", r"(?i)(blah)\s+\1", "blah BLAH\n"),
    ("-o", r"(\d+)-(\d+)-\2-\1", "12-34-34-12 1-2-3-4\n"),
    ("-o", r"(?<y>\d{4})-(?<m>\d\d)-\k<m>-\k<y>", "2024-06-06-2024 2024-06-07-2024\n"),
    ("-o", r"(a)(?:b)(c)\2", "abcc abcb\n"),
    ("-o", r"(x)(?<foo>y)(z)\3\2\1", "xyzzyx xyzxyz\n"),
    # Modifiers.
    ("-o", r"(?i)foobar", "FooBar foobar\n"),
    ("-o", r"foo(?i)bar", "fooBAR FOObar\n"),
    ("-o", r"(?i:foo)bar", "FOObar FOOBAR\n"),
    ("-o", r"((?i)a)b", "Ab AB ab\n"),
    ("-o", r"(?i)a(?-i)b", "Ab AB\n"),
    ("-o", r"a(?i)b|c", "ab aB C c\n"),
    ("-oi", r"(?-i)a|b", "A a B b\n"),
    ("-oi", r"(?s-i:more.*than).*million", "MORE than a Million\nmore than A MILLION\n"),
    ("-o", r"(?x) a b c  # comment", "abc a b c\n"),
    ("-o", r"(?x)a\ b[ ]c", "a b c abc\n"),
    ("-o", r"(?x: a b ) c", "ab c abc\n"),
    ("-o", r"(?xx)[a b]+", "ab a b\n"),
    ("-o", r"(?x)[a b]+", "ab a b\n"),
    ("-o", r'(?x) " [^"\\]*+ (?: \\(?s: .) [^"\\]*+ )*+ "', 'say "a \\" b" and "c"\n'),
    ("-c", r"(?s)a.b", "a\nb\nab\na b\n"),
    ("-o", r"(?m)^b$|a", "ab\nb\n"),
    ("-o", r"foo(?#comment)bar", "foobar foo bar\n"),
    ("-o", r"abc(?#comment between literal and its quantifier){1,3}d", "abcd abccd abcccd abccccd\n"),
    ("-o", r"(?im)foo(?-m)bar", "FOOBAR foo\n"),
    ("-c", r"(?n)(a)(?<n>b)\1", "abb\naba\n"),
    # Lookaround.
    ("-o", r"\w+(?=\t)", "one\ttwo three\tfour\n"),
    ("-o", r"foo(?!bar)\w*", "foobar foobaz food\n"),
    ("-o", r"(?<=\t)\w+", "one\ttwo three\tfour\n"),
    ("-o", r"(?<!bar)foo", "barfoo bazfoo foo\n"),
    ("-o", r"(?!foo)bar", "foobar bar\n"),
    ("-o", r"(?<=a|bc)x", "ax bcx cx\n"),
    ("-o", r"(?<=Host: |host=)\w+", "Host: one\nhost=two\nhosts three\n"),
    ("-o", r"(?<=ab?)c", "ac abc bc\n"),
    ("-o", r"(?<=\d{1,3})x", "1x 123x ax\n"),
    ("-o", r"(?<!\d{1,2})x", "1x ax 12x\n"),
    ("-o", r"(?<=^|,)\w+", "a,b,c\n"),
    ("-o", r"\w+(?=,|$)", "a,b,c\n"),
    ("-o", r"(?=(\w+))\1:", "foo: bar baz:\n"),
    ("-o", r"(?<=(a))b\1", "aba abb\n"),
    ("-c", r"(?=x)(?<=(a|aa))", "aax\nbx\n"),
    ("-o", r"\b\w+(?<!ing)\b", "sing sang singing\n"),
    ("-o", r"\b(?!\d)\w+", "abc 1abc _x\n"),
    ("-o", r"(?<=\bfoo )bar", "foo bar xfoo bar\n"),
    ("-o", r"q(?!u)\w*", "quit qatar iraq\n"),
    ("-o", r"(?<=(?<!a)b)c", "bc abc\n"),
    ("-o", r"a(?=b(?=c))\w", "abc abd\n"),
    ("-o", r"(?<=a(?=b))\w", "ab ac\n"),
    ("-o", r"^(?:(?!foo).)*$", "has foo\nno f o o\n"),
    ("-o", r"\d{1,3}(?=(?:\d{3})+(?!\d))", "1234567 12\n"),
    # Independent groups.
    ("-o", r"(?>a+)b", "aaab ab\n"),
    ("-c", r"^(?>a*)ab", "aaab\n"),
    ("-o", r"((?>a*)|(?>b*))ar", "bar aar\n"),
    ("-c", r"(?>a[bc]*c)", "abc\n"),
    ("-c", r"(?>a(?>[bc]*)c)", "abc\n"),
    ("-o", r"(?=(a+))\g{-1}b", "aaab\n"),
    ("-o", r"(?>#[ \t]*)(.+)", "#  note\n#\n"),
    ("-o", r"#[ \t]*([^ \t].*)", "#  note\n#\n"),
    ("-o", r"\((?>[^()]+|\([^()]*\))+\)", "f(a(b)c) g()\n"),
    # Conditional expressions.
    ("-o", r"(\()?[^()]+(?(1)\))", "(abc) def (ghi\n"),
    ("-o", r"(a)?(?(1)b|c)", "ab c ac\n"),
    ("-o", r"(?<q>')?\w+(?(<q>)')", "'one' two 'three\n"),
    ("-o", r"""(?'q'")?\w+(?('q')")""", '"one" two\n'),
    ("-o", r"(?(?=\d)\d{3}|[a-z]{2})", "123 ab 12 c\n"),
    ("-o", r"(?(?!a)b|ac)", "b ac ab\n"),
    ("-o", r"(a)?(?(1)b)c", "abc c ac\n"),
    ("-x", r"(?:(a)|b)(?(1)x|y)", "ax\nby\nay\nbx\n"),
    ("-o", r"\b(?(?<=-)\d+|[a-z]+)", "-12 ab\n"),
    # \K.
    ("-o", r"foo\Kbar", "foobar bar\n"),
    ("-o", r"a\Kb\Kc", "abc\n"),
    ("-o", r"(?:x\K)?y", "xy y\n"),
    ("-o", r"(a\Kb)+", "abab\n"),
    ("-o", r"\w+\K\d", "ab12\n"),
    # Repeats that can match nothing.
    ("-c", r"(o?)*x", "foox\nfo\n"),
    ("-o", r"(?:a|(?=(b)))*", "aaaaab\n"),
    ("-o", r"(a*)*b", "aab b\n"),
    ("-o", r"(a*)+$", "baa\n"),
    ("-o", r"(a|)+b", "aab\n"),
    ("-o", r"(a?)*?b", "aab\n"),
    ("-o", r"()*a", "ba\n"),
])

# unicode. Characters beyond ASCII, in both locales. Sources: the notes on -P,
# on -i and on non-ASCII characters in the GNU grep manual, perlunicode and
# perlrecharclass for \p, \X, \h, \v and \R, and the Unicode case folding data
# for the pairs under -i.
group("unicode", [
    # Literal text and the dot.
    ("-o", r"é", "café cafe\u0301\n"),
    ("-c", r"^.$", "é\na\n€\n😀\nab\n"),
    ("-o", r".", "aé€😀\n"),
    ("-c", r"^..$", "é\nab\nñu\n"),
    ("-o", r"é+", "éé e é\n"),
    ("-o", r"[éè]+", "été élève\n"),
    ("-o", r"[а-я]+", "привет мир Hello\n"),
    ("-o", r"[α-ω]+", "αβγ ΑΒΓ abc\n"),
    ("-o", r"[^a-z ]+", "abc żółć déf\n"),
    ("-o", r"[^é]+", "aébéc\n"),
    ("-c", "Λ\tω", "Λ\tω\nΛ ω\n"),
    ("-ob", r"ö", "höhö\n"),
    ("-o", r"日本語?", "日本 日本語 日\n"),
    ("-o", r"😀+", "a😀😀b\n"),
    ("-o", r"\x{e9}", "café cafe\n"),
    ("-o", r"caf\xe9", "café cafe\n"),
    ("-o", r"\x{20AC}\d+", "€100 $5\n"),
    ("-o", r"\x{1F600}", "a😀b\n"),
    ("-o", r"[\x{400}-\x{4FF}]+", "ab где cd\n"),
    ("-c", r"\303\251", "é\ne\n"),
    # Word characters and boundaries.
    ("-o", r"\w+", "naïve café_1 x-y\n"),
    ("-o", r"\W+", "naïve café—ok\n"),
    ("-o", r"\bé\w*", "é aé écu\n"),
    ("-o", r"\Bé", "é aé\n"),
    ("-o", r"\b\w+\b", "über straße 北京 x\n"),
    ("-w", r"caf", "café caf\ncafé\n"),
    ("-w", r"é", "é\naé\né!\n"),
    # Digits. The notes on -P in the GNU grep manual.
    ("-c", r"^\d$", "1\n٣\n"),
    ("-c", r"^\D$", "1\n٣\nx\n"),
    ("-c", r"^[[:digit:]]$", "1\n٣\nx\n"),
    ("-c", r"^\p{Nd}$", "1\n٣\nx\n"),
    ("-c", r"^[\d]$", "1\n٣\n"),
    ("-o", r"\d+", "１２３ 456 ٤٥٦\n"),
    # Spaces.
    ("-c", r"^a\sb$", "a b\na\u00a0b\na\u2003b\na\u3000b\na\u0085b\n"),
    ("-c", r"^a\hb$", "a\tb\na\u00a0b\na\u2003b\na\u200bb\n"),
    ("-c", r"^a\vb$", "a\u2028b\na\u0085b\na\x0cb\n"),
    ("-c", r"^a\Rb$", "a\u2028b\na\u0085b\na\rb\n"),
    ("-c", r"^a[[:space:]]b$", "a\u00a0b\na b\n"),
    ("-c", r"^a[[:blank:]]b$", "a\u3000b\na\tb\n"),
    ("-o", r"\S+", "a\u00a0b c\n"),
    # POSIX classes on text beyond ASCII.
    ("-o", r"[[:alpha:]]+", "añb 1 中文\n"),
    ("-o", r"[[:upper:]]+", "ÀBÇ abc Ωω\n"),
    ("-o", r"[[:lower:]]+", "Straße ÀB\n"),
    ("-o", r"[[:punct:]]+", "a«b»c¡d!\n"),
    ("-o", r"[[:alnum:]]+", "é1²³ ٣\n"),
    ("-c", r"^[[:xdigit:]]$", "a\nＡ\ng\n"),
    ("-c", r"^[[:word:]]+$", "naïve\nfoo-bar\n"),
    ("-c", r"^[[:print:]]+$", "é ü\n\u0085\n"),
    ("-c", r"^[[:graph:]]+$", "é\n\u00a0\n"),
    ("-c", r"^[[:cntrl:]]$", "\u0085\n\x01\na\n"),
    ("-o", r"[[:^alpha:]]+", "aé1,ñ\n"),
    # Case-insensitive matching. The notes on -i in the GNU grep manual.
    ("-io", r"ÉCOLE", "école École ECOLE\n"),
    ("-io", r"привет", "ПРИВЕТ Привет privet\n"),
    ("-ic", r"σ", "Σ\nς\nσ\ns\n"),
    ("-ic", r"ς", "Σ\nσ\nx\n"),
    ("-ic", r"s", "ſ\nS\nx\n"),
    ("-ic", r"ß", "ẞ\nSS\nss\nß\n"),
    ("-ic", r"k", "\u212a\nK\nx\n"),
    ("-ic", r"å", "Å\n\u212b\nA\n"),
    ("-ic", r"µ", "μ\nΜ\nm\n"),
    ("-ic", r"i", "İ\nı\nI\n"),
    ("-ic", r"ǆ", "ǅ\nǄ\ndž\n"),
    ("-io", r"[à-þ]+", "ÀÉÎ àéî xyz\n"),
    ("-io", r"[^é]+", "aÉbéc\n"),
    ("-ic", r"(é)\1", "éÉ\néé\née\n"),
    ("-ic", r"ａｂｃ", "ＡＢＣ\nabc\n"),
    ("-ic", r"\x{3b1}", "Α\nα\na\n"),
    # Properties.
    ("-o", r"\p{L}+", "abc дом 123 中\n"),
    ("-o", r"\pL\pN", "a1 b2 c\n"),
    ("-o", r"\p{Lu}\p{Ll}+", "Hello Élan world ÉCOLE\n"),
    ("-o", r"\p{Lt}", "ǅ Dž D\n"),
    ("-o", r"\p{L&}+", "aB中c\n"),
    ("-o", r"\p{N}+", "12 ٣ ² Ⅷ x\n"),
    ("-o", r"\p{P}+", "a,b—c«d».\n"),
    ("-o", r"\p{S}+", "a+b=c €5 ©\n"),
    ("-o", r"\p{Sc}\d+", "€5 $6 ¥7 x8\n"),
    ("-o", r"\p{Zs}+x", "a\u00a0x b x\n"),
    ("-o", r"\p{M}+", "e\u0301 a\u0300\u0302\n"),
    ("-c", r"\p{Cc}", "a\x01b\nab\n"),
    ("-c", r"\p{Cf}", "a\u200bb\nab\n"),
    ("-c", r"\p{Cn}", "\u0378\na\n"),
    ("-o", r"\P{L}+", "ab12, cd\n"),
    ("-o", r"\p{^Lu}+", "abCDef\n"),
    ("-o", r"[\p{L}\p{N}]+", "ab12 дом٣ !\n"),
    ("-o", r"[^\p{L}\s]+", "ab12, дом!\n"),
    ("-o", r"\p{Greek}+", "αβγ abc Ωmega\n"),
    ("-o", r"\p{Cyrillic}+", "мир mir\n"),
    ("-o", r"\p{Han}+", "漢字かな kanji\n"),
    ("-o", r"\p{Arabic}+", "سلام hi\n"),
    ("-o", r"\p{Latin}+", "abc ñé дом\n"),
    ("-o", r"\p{Common}+", "a1, b\n"),
    ("-o", r"\p{sc=Greek}+", "αβγ abc\n"),
    ("-o", r"\p{Script=Cyrillic}+", "мир mir\n"),
    ("-o", r"\p{scx=Han}+", "漢字、かな\n"),
    ("-o", r"\p{Script_Extensions=Latin}+", "abc дом\n"),
    ("-c", r"^\p{Any}$", "a\né\nab\n"),
    ("-o", r"\p{Alphabetic}+", "ab1 дом\n"),
    ("-o", r"\p{Uppercase}+", "ABc ÉÀ\n"),
    ("-o", r"\p{White_Space}+x", "a \u00a0x\n"),
    ("-o", r"\p{Extended_Pictographic}", "a😀b☺\n"),
    # Grapheme clusters.
    ("-o", r"\X", "e\u0301a\u0308\u0304o\n"),
    ("-c", r"^\X{2}$", "🇫🇷🇩🇪\n👨\u200d👩\u200d👧x\nab\nabc\n"),
    ("-o", r"\X", "각\u1100\u1161\n"),
])

BAD = (
    b"plain ascii\n"
    b"caf\xe9 latin1\n"
    b"lone \x80 continuation\n"
    b"lead \xc3 truncated\n"
    b"over \xc0\xaf long\n"
    b"surr \xed\xa0\x80 ogate\n"
    b"big \xf4\x90\x80\x80 value\n"
    b"ff \xff fe \xfe\n"
    b"good \xc3\xa9 utf8\n"
    b"tail \xe2\x82\n"
)

# invalid_utf8. Input that is not valid UTF-8, mostly read as text with -a.
# Sources: the sections "Character Encoding" and "File and Directory Selection"
# (--binary-files) of the GNU grep manual, and the kinds of malformed sequences
# listed in the Unicode Standard (table of well-formed UTF-8 byte sequences) and
# in Markus Kuhn's UTF-8 decoder stress test.
group("invalid_utf8", [
    ("-a", r"a", BAD),
    ("-a -c", r".", BAD),
    ("-a -o", r"\w+", BAD),
    ("-a -o", r"[^ ]+", BAD),
    ("-a -c", r"^.*$", BAD),
    ("-a -v", r"^.*$", BAD),
    ("-a -n", r"\xe9", BAD),
    ("-a -n", r"\x{e9}|\xff", BAD),
    ("-a -o", r"caf.", BAD),
    ("-a -o", r"caf\S", BAD),
    ("-a -o", r"caf[^x]", BAD),
    ("-a -o", r"\S+$", BAD),
    ("-a -c", r"\xc3", BAD),
    ("-a -c", r"lone.*continuation", BAD),
    ("-a -o", r"[\x80-\xff]+", BAD),
    ("-a -c", r"[^\x00-\x7f]", BAD),
    ("-a -i -o", r"CAF|TAIL", BAD),
    ("-a -w", r"caf", BAD),
    ("-a -x", r"tail .*", BAD),
    ("-a -o", r"\w+(?=\W)", BAD),
    ("-a -ob", r"\w+", b"ab\xffcd\xfe\xfdef\n"),
    ("-a -n -o", r"é", b"\xc3\xc3\xa9\n\xa9\xc3\xa9\xc3\n"),
    ("-a --color=always", r"b", b"a\xffb\xfe\n"),
    ("-a -c", r"^$", b"\xff\n\n\xfe\n"),
    ("-a -c", r"^\xff$", b"\xff\n\xc3\xbf\n"),
    ("-a -c", r"$", b"caf\xe9\nok\n"),
    ("-a -c", r"f$", b"caf\xe9\ncaf\n"),
    ("-a -o", r"\w+$", b"caf\xe9\nab\n"),
    ("-a -c", r"^b", b"\xffb\nb\n"),
    ("-a -o", r"^\w+", b"\x80abc def\nxyz\n"),
    ("-a -o", r"(?<=\W)b", b"a\xffb a b\n"),
    ("-a -o", r"(?<!a)b", b"a\xffb ab\n"),
    ("-a -o", r"(?<=.)b", b"\xffb ab\n"),
    ("-a -o", r"\bb\b", b"\xffb\xff ab\n"),
    ("-a -o", r"a.?b", b"a\xffb ab axb\n"),
    ("-a -o", r"a|b", b"a\xffb\n"),
    ("-a -io", r"É", b"\xff\xc3\xa9\xff\xc3\x89\n"),
    ("-a -o", r"\p{L}+", b"ab\xffcd\xc3\xa9\xc3\n"),
    ("-a -o", r"\P{L}+", b"ab\xff12\n"),
    ("-a -c", r"a.*b", b"a" + b"\xff" * 50 + b"b\na-b\n"),
    ("-a -o", r"\w+", b"\xe2\x82\xacuro \xe2\x82uro \xe2uro\n"),
    ("-a -c", r"/", b"\xc0\xaf\n/\n"),
    ("-a -o", r"[^\s]+", b"ok \xf0\x9f\x98 no \xf0\x9f\x98\x80 yes\n"),
    ("-a -o", r"x*y", b"\xffxxy\xfey\n"),
    ("-a -v", r"\S", b"\xff\n \nx\n"),
    # Without -a the input counts as binary.
    ("", r"b", b"a\xffb\n"),
    ("-c", r"b", b"a\xffb\nb\n"),
    ("-o", r"b", b"ok b\nbad \xff b\n"),
    ("-n", r"ok", b"ok 1\n\xff\nok 2\n"),
    ("-v", r"zzz", b"a\n\xff\nb\n"),
    ("-q", r"b", b"a\xffb\n"),
    ("-l", r"b", b"a\xffb\n"),
    ("--binary-files=without-match", r"b", b"a\xffb\n"),
    ("--binary-files=text -c", r"b", b"a\xffb\n"),
    ("", r"b", b"a\0b\n"),
    ("-I", r"b", b"a\0b\n"),
    ("-a", r"a.b", b"a\0b\naxb\n"),
    ("-a -c", r"q$", b"q\0\nq\n"),
    # A pattern that is not valid UTF-8, read from a file.
    (["-a", "-c", "-f", F(b"\xff\n")], b"a\xffb\nab\n"),
    (["-a", "-f", F(b"caf\xe9\n")], b"caf\xe9\ncafe\n"),
])

RECORDS = b"one\ntwo\0three\0\0four\nfive\nsix\0"

# null_data. Records that end in a NUL byte, and matches that span lines.
# Sources: the entries for -z and -o and the notes on -P in the GNU grep manual
# (the "(?s)a.b" example is its own), its Usage answer on matching across lines,
# and perlre on ^, $, \A, \Z, \z and the m and s modifiers.
group("null_data", [
    ("-z", r"two", RECORDS),
    ("-z -c", r"^", RECORDS),
    ("-z -o", r"\w+", RECORDS),
    ("-z -c", r"^two", RECORDS),
    ("-z -c", r"one$", RECORDS),
    ("-z -c", r"(?m)^two$", RECORDS),
    ("-z -c", r"one.two", RECORDS),
    ("-z -c", r"(?s)one.two", RECORDS),
    ("-z", r"(?s)a.b", "a\nb\n"),
    ("-z -c", r"one\ntwo", RECORDS),
    ("-z -c", r"one\stwo", RECORDS),
    ("-z -c", r"one\Rtwo", RECORDS),
    ("-z -c", r"one\Ntwo", RECORDS),
    ("-z -c", r"one[^x]two", RECORDS),
    ("-z -c", r"one\htwo", RECORDS),
    ("-z -c", r"one\vtwo", RECORDS),
    ("-z -o", r"\Afour", RECORDS),
    ("-z -c", r"six\z", RECORDS),
    ("-z -c", r"b$", b"a\nb\n\0c\n\0"),
    ("-z -c", r"b\Z", b"a\nb\n\0c\n\0"),
    ("-z -c", r"b\z", b"a\nb\n\0c\n\0"),
    ("-z -c", r"b\n$", b"a\nb\n\0c\n\0"),
    ("-z -c", r"(?m)b$", b"a\nb\n\0c\n\0"),
    ("-z -c", r"^c", b"a\nb\n\0c\n\0"),
    ("-z -c", r"(?m)^$", b"a\n\nb\0c\n\0"),
    ("-z -x", r"three", RECORDS),
    ("-z -x", r"one\ntwo", RECORDS),
    ("-z -x", r"one", RECORDS),
    ("-z -x", r"(?s).*", RECORDS),
    ("-z -x", r".*", RECORDS),
    ("-z -x", r"", RECORDS),
    ("-z -w", r"two", RECORDS),
    ("-z -v", r"e", RECORDS),
    ("-z -n", r"four", RECORDS),
    ("-z -b -o", r"five", RECORDS),
    ("-z -c", r"", RECORDS),
    ("-z -m1 -o", r"t\w+", RECORDS),
    ("-z --color=always", r"two", RECORDS),
    ("-z -q", r"five", RECORDS),
    ("-z -A1", r"three", RECORDS),
    ("-z -o", r"(?<=\n)\w+", RECORDS),
    ("-z -o", r"\w+(?=\n)", RECORDS),
    ("-z -c", r"\n", RECORDS),
    ("-z", r"b", b"a\0b"),
    ("-z -c", r"^line2$", b"line1\nline2\nline3\n"),
    ("-z -c", r"(?m)^line2$", b"line1\nline2\nline3\n"),
    ("-z -o", r"(?m)^line\d$", b"line1\nline2\nline3\n"),
    ("-z -o", r"(?s)BEGIN.*?END", b"x\nBEGIN\na\nEND\ny\nBEGIN b END\n"),
    ("-z -o", r"start\n(?:  .*\n)+", b"start\n  one\n  two\nend\n"),
    ("-z -o", r"\{[^{}]*\}", b"a {\n  x: 1\n}\nb {}\n"),
    ("-z -o", r"(?s)<!--.*?-->", b"<p>\n<!-- multi\nline -->\n</p>\n"),
    ("-z -o", r"[^\n]*\n[^\n]*needle", b"l1\nl2\nthe needle\nl4\n"),
    ("-z -c", r"foo\s+bar", b"foo\nbar\n"),
    ("-z -q", r"foo[[:space:]]+bar", b"foo\nbar\n"),
    ("-z -o", r"a.b", b"a\rb a\nb\0"),
    ("-z -o", r"\w+$", b"a\nb\nc\0"),
    ("-z -o", r"(?m)\w+$", b"a\nb\nc\0"),
    ("-z -o", r"^\w+", b"a\nb\0c\nd\0"),
    ("-z -o", r"(?m)^\w+", b"a\nb\0c\nd\0"),
    ("-z -c", r"(?m)\Ab", b"a\nb\0b\0"),
    ("-z -c", r"a\0b", b"a\0b\0"),
    ("-z -c", r"x", b""),
    ("-z -c", r"^$", b"\n\0\0"),
    ("-z -io", r"é\n?", "É\né\0x\0"),
    ("-z -o", r"(?s).+", b"a\nb\0c\0"),
    ("-z -o", r".+", b"a\nb\0c\0"),
    ("-z -o", r"\n\n", b"a\n\nb\0"),
    ("-z -a -c", r"b", b"a\xffb\0c\0"),
])

# empty_matches. Patterns that can match the empty string, with the options
# that show how such a match selects a line and how the search goes on after
# it. Sources: the entries for -o ("matched non-empty parts"), --color, -c, -v,
# -w and -x in the GNU grep manual, and perlre, "Repeated Patterns Matching a
# Zero-length Substring".
group("empty_matches", [
    ("-o", r"b*", "abbc\nxyz\n"),
    ("-o", r"a*?", "aaa\n"),
    ("-o", r"", "abc\n"),
    ("-c", r"", "a\n\nb\n"),
    ("", r"", "a\n\n"),
    ("-v", r"", "a\n\n"),
    ("-x", r"", "a\n\nb\n"),
    ("-w", r"", "ab\n\n a b\n-\n"),
    ("-on", r"\b", "ab\n\n"),
    ("-c", r"\b", "ab\n\n!!\n"),
    ("-c", r"\B", "ab\n\na\n"),
    ("-o", r"^", "abc\n"),
    ("-c", r"^", "a\n\n"),
    ("-c", r"$", "a\n\n"),
    ("-o", r"$", "abc\n"),
    ("-o", r"(?=a)", "banana\n"),
    ("-c", r"(?=a)", "banana\nxyz\n"),
    ("-c", r"(?!a)", "a\n\n"),
    ("-c", r"(?<=a)", "ba\nb\n"),
    ("-c", r"(?<!a)", "a\n"),
    ("-o", r"a|", "bab\n"),
    ("-o", r"|a", "bab\n"),
    ("-o", r"a??", "aa\n"),
    ("-o", r"(a|)+", "aab\n"),
    ("-o", r"\d*", "ab12cd345\n"),
    ("-ob", r"x*", "axxbx\n"),
    ("-o", r"y*|a", "ayya\n"),
    ("-o", r"a|y*", "ayya\n"),
    ("-o", r"\b|\w+", "ab cd\n"),
    ("-o", r"\w+|\b", "ab cd\n"),
    ("-o", r"\K", "ab\n"),
    ("-o", r"a\K", "aab\n"),
    ("-o", r"a\Kb|a\K", "aab\n"),
    ("-o", r"(?<=a)(?=b)", "ab\n"),
    ("--color=always", r"x*", "axxb\n"),
    ("--color=always", r"^", "abc\n"),
    ("--color=always", r"b*", "abc\n\n"),
    ("--color=always -o", r"a*", "baab\n"),
    ("-c", r"z*", "abc\n\ndef\n"),
    ("-v", r"z*", "abc\n"),
    ("-vc", r"^$", "a\n\nb\n\n"),
    ("-x", r"a*", "aaa\n\nab\n"),
    ("-x", r"(a|b)*", "abab\nabc\n\n"),
    ("-w", r"a*", "aaa b\nbaaa\n\n"),
    ("-wo", r"a*", "aaa b a\n"),
    ("-o", r"(?:)", "ab\n"),
    ("-c", r"()", "ab\n\n"),
    ("-o", r"a*b*", "aabb ab ba\n"),
    ("-o", r"[^,]*", "a,,b,\n"),
    ("-m1 -c", r"x*", "a\nb\n"),
    ("-o", r"\s*$", "ab  \ncd\n"),
    ("-on", r"\s*", " a  b\n"),
    ("-o", r"(?<=\d)(?=(?:\d{3})+\b)", "1234567\n"),
    ("-c", r"(?<=\d)(?=(?:\d{3})+\b)", "1234567\n12\n"),
    ("-o", r".*?", "abc\n"),
    ("-o", r".*", "abc\n\n"),
    ("-o", r"a*$", "baa\n"),
    ("-o", r"^a*", "aab\nbaa\n"),
    ("-o", r"é*", "aééb\n"),
    ("-o", r"x*", "é\n"),
    ("-o", r"^|\xa9", "é©\n"),
])

# grep_flags. The options of grep next to -P. Sources: the GNU grep manual,
# sections "Matching Control", "General Output Control", "Output Line Prefix
# Control", "Context Line Control" and "Other Options", and the public
# uutils/grep issues 180 and 181.
group("grep_flags", [
    # -i.
    ("-i", r"abc", "ABC\naBc\nabd\n"),
    ("-io", r"[a-c]+", "aBcD\n"),
    ("-io", r"[^a-c]+", "aBcDe\n"),
    ("-i", r"\x41", "a\nb\n"),
    ("--ignore-case -c", r"x", "X\nx\ny\n"),
    ("-i --no-ignore-case", r"a", "A\na\n"),
    ("-y", r"a", "A\nb\n"),
    ("-i", r"[[:upper:]]", "a\nA\n1\n"),
    ("-i", r"\p{Lu}", "a\nA\n1\n"),
    # -v.
    ("-v", r"\d", "a1\nb\n2\n"),
    ("-vc", r"^#", "#a\nb\n#c\n"),
    ("-vn", r"a|b", "a\nc\nb\nd\n"),
    ("-vx", r"\w+", "ab\na b\n\n"),
    ("-vw", r"a", "a\nab\nb a\n"),
    ("-vo", r"a", "a\nb\n"),
    ("-vi", r"A", "a\nb\n"),
    # -c, -m, -q, -s, -l and -L.
    ("-c", r"a", "a\nba\nc\n"),
    ("-m2", r"a", "a1\na2\na3\n"),
    ("-m1 -c", r"a", "a\na\n"),
    ("-m0", r"a", "a\n"),
    ("-m2 -o", r"\d", "1 2\n3\n4\n"),
    ("-m1 -v", r"a", "a\nb\nc\n"),
    ("--max-count=1 -n", r"b", "a\nb\nb\n"),
    ("-m1 -A1", r"a", "a\nb\na\n"),
    ("-q", r"a", "a\n"),
    ("-q", r"(", "a\n"),
    ("-s", r"(", "a\n"),
    ("-l", r"a", "a\n"),
    ("-L", r"a", "b\n"),
    ("-lv", r"a", "a\n"),
    ("--label=in -H", r"a", "a\n"),
    ("--label=in -l", r"a", "a\n"),
    ("-H -n -b", r"b", "a\nb\n"),
    ("-c -H", r"a", "a\na\n"),
    ("-Z -l", r"a", "a\n"),
    ("-T -n", r"a", "a\n"),
    # -n, -b and -o.
    ("-n", r"b", "a\nb\nab\n"),
    ("-b", r"b", "a\nb\nab\n"),
    ("-bo", r"b+", "abb\nxb\n"),
    ("-nbo", r"\w+", "ab cd\nef\n"),
    ("-on", r"a.", "ab ac\nad\n"),
    ("-oc", r"a", "aaa\na\n"),
    ("--only-matching --line-number", r"\d+", "a1b22\n\n333\n"),
    # Context.
    ("-A1", r"b", "a\nb\nc\nd\n"),
    ("-B1", r"c", "a\nb\nc\nd\n"),
    ("-C1", r"c", "a\nb\nc\nd\ne\n"),
    ("-A1 -n", r"a", "a\nb\nc\na\nd\n"),
    ("-C1 --no-group-separator", r"^[ae]$", "a\nb\nc\nd\ne\n"),
    ("--group-separator=## -A0", r"^[ac]$", "a\nb\nc\n"),
    ("-o -A1", r"a", "a\nb\n"),
    ("-2", r"c", "a\nb\nc\nd\ne\nf\n"),
    ("-A1 -v", r"b", "a\nb\nc\n"),
    ("-c -A2", r"a", "a\nb\n"),
    # --color.
    ("--color=always", r"[aeiou]+", "queue rhythm\nxyz\n"),
    ("--color=always -n", r"b", "a\nb\n"),
    ("--color=always -o", r"\w+", "ab cd\n"),
    ("--color=always -v", r"a", "a\nb\n"),
    ("--color=always -i", r"A", "banana\n"),
    ("--color=always -A1", r"a", "a\nb\n"),
    ("--color=always -b -H", r"b", "ab\n"),
    ("--color=always", r"a\Kb", "ab\n"),
    ("--color=always", r"(?<=a)b(?=c)", "abc\n"),
    ("--color=always -w", r"a", "a ab a\n"),
    ("--color=always -x", r"a.c", "abc\n"),
    ("--colour=always -c", r"a", "a\n"),
    ("--color=always", r"é", "aéb\n"),
    # -w and -x.
    ("-w", r"@", "@\na@b\n@x\n"),
    ("-w", r"foo", "foo\nfoobar\nfoo-bar\n_foo\nfoo1\n a foo.\n"),
    ("-wo", r"\w+", "ab cd\n"),
    ("-w", r"a.c", "abc\nxabc abc\nxabc\n"),
    ("-w", r"a.*c", "xabc abc\n"),
    ("-wo", r"ab|abc", "abc ab\n"),
    ("-w", r"foo\Kbar", "foobar\nfoobarx\nxfoobar\n"),
    ("-x", r"key=\K.*", "key=value\nxkey=v\n"),
    ("-w", r"foo \Kbar", "xfoo bar\nfoo bar\n"),
    ("-x", r"b|bc|c", "bc\nb\ncb\n"),
    ("-x -w", r"a", "a\na b\n"),
    ("-xi", r"abc", "ABC\nABCD\n"),
    ("-x", r"^a$", "a\naa\n"),
    ("-x", r"a$|^b", "a\nb\nab\n"),
    ("-w", r"\Ba", "ba\na\n"),
    ("-w", r"\.\d+\.", "x.5.y\n .5. \n"),
    ("-w", r"(?i)ab", "AB\nxAB\n"),
    ("-x", r"(?x)a b # c", "ab\nabc\n"),
    ("-w", r"(?x)a b # c", "ab\nabc\n"),
    ("--word-regexp --line-number", r"\d+", "a 12 b\na12b\n"),
    ("--line-regexp --count", r"\d+", "12\n1 2\n"),
    # Where the pattern comes from.
    (["-e", r"a\d"], "a1\nb\n"),
    (["-e", "a", "-e", "a"], "a\nb\n"),
    (["-f", F("b.r\n")], "bar\nbaz\n"),
    (["-f", F("b.r\nb.r\n")], "bar\nbaz\n"),
    (["-f", F("")], "a\n"),
    (["-f", F("\n")], "a\n\n"),
    (["-f", F("a\\d")], "a1\nb\n"),
    (["--regexp=^a", "-c"], "a\nba\n"),
    (["-e", "-x"], "-x\nx\n"),
    (["--", "-v"], "-v\nv\n"),
    (["-ow", "-e", r"\d+"], "12 a34 56\n"),
    (["--perl-regexp", r"\d"], "1\na\n"),
    (["-f", F("a\n"), "-e", "a"], "a\nb\n"),
    (["--file", F("^x\n"), "-n"], "ax\nxa\n"),
    # File operands.
    ([r"a\d", F("a1\nb\n")], ""),
    ([r"a\d", F("a1\n"), F("a2\nx\n")], ""),
    (["-c", r"a", F("a\n"), F("b\n")], ""),
    (["-l", r"a", F("a\n"), F("b\n")], ""),
    (["-L", r"a", F("a\n"), F("b\n")], ""),
    (["-h", "-n", r"a", F("a\n"), F("xa\n")], ""),
    (["-o", r"\d+", F("a1\n"), "-"], "22\n"),
    ([r"a", "no-such-file"], ""),
    (["-s", r"a", "no-such-file", F("a\n")], ""),
    (["-H", "-o", r"b.", F("abc\n")], ""),
    # Options written together.
    ("-ciw", r"the", "The the\nother\n"),
    ("-noi", r"b+", "aBb\nB\n"),
    ("-xvn", r"\s*", "a\n \n\n"),
])

# pattern_errors. Patterns and invocations that the reference refuses. The
# check is the exit status, and the wording of the message is counted apart.
# Sources: the diagnostics that perldiag lists for regular expressions, the
# restrictions stated in pcre2pattern and pcre2syntax (unknown escapes, the long
# property names of Perl), and the public uutils/grep issues 3, 34 and 171. One
# property name comes from the notes on -P in the GNU grep manual.
group("pattern_errors", [
    # Groups.
    ("", r"(", "a\n"),
    ("", r")", "a\n"),
    ("", r"((a)", "a\n"),
    ("", r"(a))", "a\n"),
    ("", r"(?:a", "a\n"),
    ("", r"(?=a", "a\n"),
    ("", r"(?<n>a", "a\n"),
    ("", r"a(?#b", "a\n"),
    ("", r"(?", "a\n"),
    ("", r"(?<", "a\n"),
    ("", r"(?P", "a\n"),
    ("", r"(?P<n", "a\n"),
    ("", r"(?'n", "a\n"),
    ("", r"(?<n>a)(?<n>b)", "ab\n"),
    ("", r"(?<1n>a)", "a\n"),
    ("", r"(?<>a)", "a\n"),
    ("", r"(?<n-m>a)", "a\n"),
    ("", r"(?P<n>a)(?P=m)", "aa\n"),
    ("", r"(?z)a", "a\n"),
    ("", r"(?i", "a\n"),
    ("", r"(?>", "a\n"),
    ("", r"(?<!a", "a\n"),
    ("", r"(?(", "a\n"),
    ("", r"(?(1)a|b|c)(d)", "a\n"),
    ("", r"(?(2)a)(b)", "a\n"),
    ("", r"(?(<n>)a)", "a\n"),
    # Quantifiers.
    ("", r"*", "a\n"),
    ("", r"+a", "a\n"),
    ("", r"?a", "a\n"),
    ("", r"a**", "a\n"),
    ("", r"(+a)", "a\n"),
    ("", r"(?:*)", "a\n"),
    ("", r"a|*", "a\n"),
    ("", r"^*", "a\n"),
    ("", r"a{2,1}", "a\n"),
    ("", r"a{65536}", "a\n"),
    ("", r"a{1,65536}", "a\n"),
    ("", r"a{99999999999}", "a\n"),
    ("-o", r"{2}", "a{2}\naa\n"),
    # Character classes.
    ("", r"[", "a\n"),
    ("", r"[a", "a\n"),
    ("", r"[]", "a\n"),
    ("", r"[^]", "a\n"),
    ("", r"[\]", "a\n"),
    ("", r"[b-a]", "a\n"),
    ("", r"[a-\d]", "a\n"),
    ("", r"[\d-z]", "a\n"),
    ("", r"[[:foo:]]", "a\n"),
    ("", r"[[:alpha:]", "a\n"),
    ("", r"[:alpha:]", "a\n"),
    ("", r"[[.a.]]", "a\n"),
    ("", r"[[=a=]]", "a\n"),
    ("", r"[a-[:digit:]]", "a\n"),
    ("", r"[\p{Foo}]", "a\n"),
    ("", r"[\x{100}-\x{ff}]", "a\n"),
    # Escapes.
    ("", "\\", "a\n"),
    ("", "abc\\", "abc\n"),
    ("", r"\c", "a\n"),
    ("", r"\x{", "a\n"),
    ("", r"\x{}", "a\n"),
    ("", r"\x{zz}", "a\n"),
    ("", r"\x{110000}", "a\n"),
    ("", r"\x{ffffffffff}", "a\n"),
    ("", r"\o{8}", "a\n"),
    ("", r"\N{name}", "a\n"),
    ("", r"\p{Foo}", "a\n"),
    ("", r"\p{", "a\n"),
    ("", r"\p", "a\n"),
    ("", r"\pX", "a\n"),
    ("-o", r"\p{Letter}+", "abc 12\n"),
    ("-o", r"\p{IsAlpha}+", "abc 12\n"),
    ("-c", r"^\p{General_Category: Decimal_Number}$", "1\n٣\nx\n"),
    ("", r"\k", "a\n"),
    ("", r"(?<n>a)\k<n", "a\n"),
    ("", r"\k<n>", "a\n"),
    ("", r"\1", "a\n"),
    ("", r"(a)\2", "aa\n"),
    ("", r"\g1", "a\n"),
    ("", r"\L", "a\n"),
    ("", r"\Ua", "a\n"),
    ("", r"\la", "a\n"),
    ("", r"\ua", "a\n"),
    ("", r"\i", "i\n"),
    ("", r"\y", "y\n"),
    ("", r"\M", "M\n"),
    # Lookbehind and \K.
    ("", r"(?<=a+)b", "ab\n"),
    ("", r"(?<!a+b)c", "abc\n"),
    ("", r"(?<=a{2,})b", "aab\n"),
    ("", r"(?<=a\K)b", "ab\n"),
    ("", r"(?=a\K)a", "a\n"),
    # Size limits.
    ("", r"(?:a{60000}){60000}", "a\n"),
    ("", "(" * 300 + "a" + ")" * 300, "a\n"),
    # The pattern list and the matcher options.
    (["-e", "a", "-e", "b"], "a\nb\n"),
    (["-f", F("a\nb\n")], "a\nb\n"),
    (["a\nb"], "a\nb\n"),
    (["-e", "a", "-f", F("b\n")], "a\nb\n"),
    (["-E", "a"], "a\n"),
    (["-F", "a"], "a\n"),
])

LOGLINES = "".join(
    f"2024-01-15 10:30:{i % 60:02} INFO worker-{i} handled in {i % 1000}ms\n" for i in range(20000)
)
MANY_WORDS = r"\b(?:" + "|".join(f"w{i:03}x" for i in range(300)) + r")\b"
NUMBERED = "".join(f"line {i} w{i % 600:03}x end\n" for i in range(3000))

# expensive. Patterns and inputs that cost a naive matcher much time, each with
# its true result as the fourth item. Every process has the same time limit.
# Sources: the OWASP page on regular expression denial of service, the warning
# and the parenthesis example in perlre ("Backtracking", "(?>pattern)"), the
# "catastrophic backtracking" article of regular-expressions.info, README.md and
# PERFORMANCE.md of fancy-regex, and two patterns from public write-ups on slow
# matching (trailing white space on a long line, and ".*.*=.*").
group("expensive", [
    ("-c", r"(a|b)*c", "ab" * 50000 + "\n", (1, b"0\n")),
    ("-c", r"(a|b)*c", "ab" * 50000 + "c\n", (0, b"1\n")),
    ("-c", r"^(a+)+$", "a" * 30 + "b\n", (1, b"0\n")),
    ("-c", r"^(a|aa)+$", "a" * 40 + "b\n", (1, b"0\n")),
    ("-c", r"^(a|a?)+$", "a" * 30 + "b\n", (1, b"0\n")),
    ("-c", r"^([a-zA-Z]+)*$", "a" * 32 + "!\n", (1, b"0\n")),
    ("-c", r"(x+x+)+y", "x" * 40 + "\n", (1, b"0\n")),
    ("-c", r"^(.*a){12}$", "a" * 24 + "b\n", (1, b"0\n")),
    ("-c", r"^([a-zA-Z0-9])(([\-.]|[_]+)?([a-zA-Z0-9]+))*(@){1}[a-z0-9]+[.]{1}(([a-z]{2,3})|([a-z]{2,3}[.]{1}[a-z]{2,3}))$",
     "a" * 28 + "!\n", (1, b"0\n")),
    ("-c", r"^(([a-z])+.)+[A-Z]([a-z])+$", "a" * 34 + "!\n", (1, b"0\n")),
    ("-c", r"((a{0,5}){0,5})*[c]", "a" * 12 + "\n", (1, b"0\n")),
    ("-c", r"\((([^()]+|\([^()]*\))+)\)", "((()" + "a" * 28 + "\n", (1, b"0\n")),
    ("-c", r"\(((?>[^()]+)|\([^()]*\))+\)", "((()" + "a" * 100000 + "\n", (1, b"0\n")),
    ("-c", r"\s+$", " " * 12000 + "x\n", (1, b"0\n")),
    ("-c", r"(\w+\s?)+$", "word " * 12 + "!\n", (1, b"0\n")),
    ("-c", r"^(.*?,){11}P", ",".join(str(i) for i in range(1, 19)) + "\n", (1, b"0\n")),
    ("-c", r"(a|b|ab)*bc", "ab" * 28 + "ac\n", (1, b"0\n")),
    ("-c", r"(a|b|ab)*bc", "ab" * 28 + "acbc\n", (0, b"1\n")),
    ("-c", r"(a|b|ab)*(?=c)", "ab" * 28 + "\n", (1, b"0\n")),
    ("-c", r"[\w.+-]+@[\w-]+\.[\w.-]+", "a" * 12000 + "@\n", (1, b"0\n")),
    ("-c", r".*.*=.*", "x=" + "x" * 12000 + "\n", (0, b"1\n")),
    ("-c", r"^1?$|^(11+?)\1+$", "1" * 10007 + "\n", (1, b"0\n")),
    ("-c", r"^(.+)\1+$", "ab" * 5000 + "\n" + "ab" * 2500 + "c\n", (0, b"1\n")),
    ("-c", MANY_WORDS, NUMBERED, (0, b"1500\n")),
    ("-c", r"^(?:a{1,100}){1,100}$", "a" * 5000 + "\n", (0, b"1\n")),
    ("-c", r"[a-z]{500}\d", "a" * 4000 + "1\n" + "a" * 4000 + "\n", (0, b"1\n")),
    ("-c", "(" * 50 + "a" + ")" * 50, "a\nb\n", (0, b"1\n")),
    ("-c", "x" * 2000 + "y", "x" * 3000 + "y\n" + "x" * 3000 + "\n", (0, b"1\n")),
    ("-c", r"(?<=worker-)\d+5\b", LOGLINES, (0, b"1999\n")),
    ("-c", r"(\d)\1ms", LOGLINES, (0, b"1980\n")),
    ("-c", IPV6, LOGLINES, (1, b"0\n")),
    ("-o", r"(?<=,)[^,]*(?=,)", ",".join(str(i) for i in range(10000)) + "\n",
     (0, "".join(f"{i}\n" for i in range(1, 9999)).encode())),
    ("-o", r"\w+", "ab cd " * 10000 + "\n", (0, b"ab\ncd\n" * 10000)),
    ("-cw", r"a+", "a" * 5000 + "b a\n", (0, b"1\n")),
])

# rare_pcre2. Features that few patterns use: backtracking control verbs,
# recursion and subroutine calls, callouts, the option settings at the start of
# a pattern, script runs, branch reset and the other syntax that only PCRE2
# has. The category is kept apart so that its weight stays visible. Sources:
# perlre ("Special Backtracking Control Verbs", "(?PARNO)", "(?(condition)...)",
# "Branch Reset", "Script Runs"), pcre2syntax and pcre2pattern, and the note on
# (?aD) in the GNU grep manual.
group(RARE, [
    # Backtracking control verbs.
    ("-c", r"a(*FAIL)|b", "a\nb\n"),
    ("-o", r"a+(*F)|a", "aaa\n"),
    ("-o", r"a(*ACCEPT)b", "ab ac\n"),
    ("-o", r"(A(A|B(*ACCEPT)|C)D)(E)", "AB ACDE\n"),
    ("-c", r"a+(*COMMIT)b", "aaac aab\n"),
    ("-o", r"a(*COMMIT)b|ac", "ac ab\n"),
    ("-o", r"a+(*PRUNE)b", "aaac aab\n"),
    ("-o", r"a+(*SKIP)b|.", "aaac\n"),
    ("-o", r'"[^"]*"(*SKIP)(*F)|\w+', 'say "not this" but this\n'),
    ("-o", r"\bfoo\b(*SKIP)(*FAIL)|\b\w+\b", "foo bar foobar\n"),
    ("-o", r"a(*MARK:m)a+(*SKIP:m)b|a", "aaac\n"),
    ("-o", r"(?:a(*THEN)b|ac)", "ac ab\n"),
    ("-o", r"(?:a(*PRUNE)b|ac)", "ac ab\n"),
    ("-c", r"a(*MARK:x)b", "ab\nb\n"),
    ("-c", r"a(*:x)b", "ab\nac\n"),
    ("-c", r"a(*PRUNE:n)b", "ab\nac\n"),
    ("-c", r"a(*THEN:n)b|c", "c\nab\nad\n"),
    ("-c", r"a(*COMMIT:n)b", "ab\nxab\n"),
    ("-c", r"a(*FAIL:n)|b", "b\na\n"),
    ("-o", r"a(*ACCEPT:n)b", "ab\n"),
    # Recursion and subroutine calls.
    ("-o", r"(\((?:[^()]++|(?-1))*+\))", "x(a(b)c)y (d\n"),
    ("-o", r"(?x) ( foo ( \( ( (?: (?> [^()]+ ) | (?2) )* ) \) ) )", "foo(bar(baz)+baz(bop)) foo(x\n"),
    ("-o", r"\((?:[^()]|(?R))*\)", "(a(b)(c(d))) (e\n"),
    ("-x", r"a(?0)?b", "aabb\nab\naab\n"),
    ("-x", r"(a|b(?1)c)", "bbacc\na\nbac\nbc\n"),
    ("-o", r"(?+1)-(\d\d)", "12-34 1-23\n"),
    ("-x", r"(?<p>\((?&p)*\))+", "(()())\n(()\n()()\n"),
    ("-x", r"(?P<p>a(?P>p)?b)", "aaabbb\nab\naab\n"),
    ("-o", r"(?<d>\d\d):\g<d>:\g<d>", "12:34:56 1:2:3\n"),
    ("-o", r"(\w)\g<1>", "ab aa\n"),
    ("-o", r"(?<w>\w)\g'w'", "ab c\n"),
    ("-o", r"\g<+1>(\d)", "12 3\n"),
    ("-o", r"(\d)\g<-1>", "12 3\n"),
    ("-o", r"(a|b)(?1)", "ab aa c\n"),
    ("-x", r"((.)(?1)\2|.?)", "racecar\nabba\nabc\n"),
    ("-xi", r"(?:((.)(?1)\2|)|((.)(?3)\4|.))", "level\nAbba\nabca\n"),
    ("-o", r"<(\w+)>(?:[^<]|(?R))*</\1>", "<a><b>x</b></a> <c>y</d>\n"),
    ("-o", r"(?x)< (?: (?(R) \d++ | [^<>]*+) | (?R)) * >", "<abc<123>def> <x<y>>\n"),
    ("-x", r"(?<n>a(?(R&n)b|c)(?&n)?)", "acab\nac\nabab\n"),
    ("-x", r"(a(?(R1)b|c)(?1)?)", "acab\nab\n"),
    ("-x", r"(?&byte)(?:\.(?&byte)){3}(?(DEFINE)(?<byte>25[0-5]|2[0-4]\d|1?\d?\d))", "192.168.1.1\n256.1.1.1\n"),
    ("-o", r"(?x)(?<NAME>(?&NAME_PAT))=(?<ADDR>(?&ADDRESS_PAT)) (?(DEFINE) (?<NAME_PAT>[a-z]+) (?<ADDRESS_PAT>\d+) )", "host=42 x=y\n"),
    ("-c", r"(?(DEFINE)(a))b", "b\na\n"),
    ("-o", r"(?1)x(\d)", "1x2 ax3\n"),
    ("-c", r"^(a)(?1)\1$", "aaa\naab\n"),
    ("-o", r"(a)(?i:(?1))", "aA aa\n"),
    # Callouts.
    ("-c", r"a(?C)b", "ab\nac\n"),
    ("-o", r"(?C1)\d+(?C2)", "a12\n"),
    ("-c", r'a(?C"text")b', "ab\nac\n"),
    ("-c", r"a(?C'x''y')b", "ab\n"),
    # Settings at the start of the pattern.
    ("-c", r"(*UTF)é", "é\ne\n"),
    ("-a -c", r"(*UCP)^\w$", b"\xe9\na\n-\n"),
    ("-c", r"(*UTF)(*UCP)^\w$", "é\n-\n"),
    ("-c", r"(*UCP)(*UTF)\bé", "é\n-é\n=\n"),
    ("-c", r"(*ANYCRLF)a$", "a\r\nab\n"),
    ("-c", r"(*CR)a$", "a\r\nb\n"),
    ("-c", r"(*CRLF)a.b", "a\rb\naxb\nab\n"),
    ("-c", r"(*LF)a$", "a\r\na\n"),
    ("-c", r"(*ANY)a$", "a\x0b\na\x0c\nab\n"),
    ("-c", r"(*ANYCRLF)^a.b$", "a\rb\na-b\n"),
    ("-c", r"(*BSR_ANYCRLF)a\Rb", "a\x0bb\na\rb\n"),
    ("-c", r"(*BSR_UNICODE)a\Rb", "a\x0bb\na\rb\n"),
    ("-c", r"(*LIMIT_MATCH=50)(a+)+b\d", "ab1\naaaaaaaaaaaaaaaaaaab\n"),
    ("-c", r"(*LIMIT_MATCH=100000)a+b", "aaab\nb\n"),
    ("-c", r"(*LIMIT_DEPTH=5)(a(b(c(d(e(f(g)))))))", "abcdefg\n"),
    ("-c", r"(*LIMIT_HEAP=1)a", "a\nb\n"),
    ("-c", r"(*LIMIT_RECURSION=1000)a", "a\nb\n"),
    ("-o", r"(*NO_AUTO_POSSESS)a+b", "aab ab\n"),
    ("-o", r"(*NO_START_OPT)a+b", "aab b\n"),
    ("-c", r"(*NO_DOTSTAR_ANCHOR).*b", "ab\na\n"),
    ("-c", r"(*NO_JIT)a", "a\nb\n"),
    ("-o", r"(*NOTEMPTY)a*", "baa\n"),
    ("-c", r"(*NOTEMPTY)a*", "b\n"),
    ("-c", r"(*NOTEMPTY_ATSTART)a*", "b\n"),
    ("-ic", r"(*CASELESS_RESTRICT)k", "\u212a\nK\nx\n"),
    ("-c", r"(*UTF)(*ANYCRLF)(*NO_START_OPT)a$", "a\r\nb\n"),
    # Assertions and groups by name, script runs.
    ("-o", r"\w+(*pla:\t)", "one\ttwo\n"),
    ("-o", r"foo(*nla:bar)\w*", "foobar foobaz\n"),
    ("-o", r"(*plb:\t)\w+", "one\ttwo\n"),
    ("-o", r"(*nlb:bar)foo", "barfoo bazfoo\n"),
    ("-o", r"(*positive_lookahead:a)\w", "ba\n"),
    ("-o", r"(*negative_lookbehind:a)b", "ab cb\n"),
    ("-o", r"(*atomic:a+)b", "aab ab\n"),
    ("-c", r"^(*atomic:a*)ab", "aaab\n"),
    ("-o", r"(*sr:\w+)", "abc αβγ aβc\n"),
    ("-o", r"(*script_run:\p{Nd}+)", "123 ١٢٣ 1٢3\n"),
    ("-o", r"(*asr:\w+)", "abc aβc\n"),
    ("-o", r"(?*ab)\w", "ab cd\n"),
    ("-o", r"(?<*a)b", "ab cb\n"),
    ("-o", r"(*napla:ab)\w\w", "abc\n"),
    ("-o", r"(*naplb:a)b", "ab cb\n"),
    # Branch reset.
    ("-o", r"(?|(Mon)day|(Tues)day|(Sat)urday) \1", "Monday Mon Tuesday Tues Saturday Sun\n"),
    ("-o", r"(a)(?|x(y)z|(p(q)r)|(t)u(v))(z)\4\1", "axyzzza apqrzza atuvzaz\n"),
    ("-o", r"(?|(a)|(b))\1", "aa bb ab\n"),
    ("-o", r"(?|(?<n>a)|(?<n>b))\k<n>", "aa bb ab\n"),
    # Other syntax of PCRE2.
    ("-c", r"(?(VERSION>=10)a|b)", "a\nb\n"),
    ("-c", r"(?(VERSION>=99)a|b)", "a\nb\nb\n"),
    ("-o", r"\N{U+41}\N{U+E9}", "Aé A\n"),
    ("-c", r"(?J)(?<n>a)|(?<n>b)", "a\nb\nc\n"),
    ("-o", r"(?J)(?:(?<n>a)|(?<n>b))\k<n>", "aa bb ab\n"),
    ("-o", r"(?U)a+", "aaa\n"),
    ("-o", r"(?U)a+?", "aaa\n"),
    ("-io", r"a(?^)a", "AA Aa aA\n"),
    ("-io", r"(?^i:a)(?^:b)", "AB Ab\n"),
    ("-c", r"(?aD)^\d$", "1\n٣\n"),
    ("-c", r"(?-aD)^\d$", "1\n٣\n"),
    ("-c", r"(?a)^\w$", "é\na\n"),
    ("-ic", r"(?r)k", "\u212a\nK\nx\n"),
    ("-c", r"^\C\C$", "é\nab\nabc\n"),
    ("-o", r"\p{Xan}+", "ab1 дом!\n"),
    ("-o", r"\p{Xwd}+", "a_1 -\n"),
    ("-o", r"\p{Xsp}+x", "a \tx\n"),
    ("-c", r"\p{Xuc}", "$\na\n@\n"),
    ("-o", r"\p{Bidi_Class:AL}+", "سلام hi\n"),
    ("-o", r"\p{bc=R}+", "שלום hi\n"),
    ("-o", r"\p{ greek }+", "αβγ abc\n"),
    ("-o", r"\p{Grek}+", "αβγ abc\n"),
    ("-o", r"(a)?(?(-1)b|c)", "ab c\n"),
    ("-o", r"(?[ [a-z] - [aeiou] ])+", "hello\n"),
    ("-o", r"(?[ \p{Greek} & \p{Lu} ])+", "ΑΒγ\n"),
])

# The runner.


def expand(tmp):
    """The cases as (category, arguments, input, true result). Their files go to tmp."""
    out, seen, files = [], set(), 0
    for name, cases in GROUPS:
        for case in cases:
            truth = None
            if isinstance(case[0], list):
                args, data = case
            else:
                opts, pattern, data = case[:3]
                truth = case[3] if len(case) > 3 else None
                args = opts.split() + (["-e", pattern] if pattern.startswith("-") else [pattern])
            data = data.encode() if isinstance(data, str) else data
            key = (tuple(a.content if isinstance(a, F) else a for a in args), data)
            if key in seen:
                sys.exit(f"duplicate case in {name}: {ascii(args)}")
            seen.add(key)
            real = ["-P"]
            for a in args:
                if isinstance(a, F):
                    files += 1
                    if tmp:
                        with open(os.path.join(tmp, f"f{files}"), "wb") as f:
                            f.write(a.content)
                    a = f"f{files}"
                real.append(a)
            out.append((name, real, data, truth))
    return out


def stop(process):
    """End the process and the processes that it started."""
    if os.name == "nt":
        subprocess.run(["taskkill", "/F", "/T", "/PID", str(process.pid)], capture_output=True)
    else:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


def run(program, args, data, locale, cwd):
    env = {"PATH": os.environ.get("PATH", ""), "LC_ALL": locale, "TERM": "xterm"}
    if "SYSTEMROOT" in os.environ:
        env["SYSTEMROOT"] = os.environ["SYSTEMROOT"]
    # A program that ends in .py runs with this Python. It helps to try the script.
    command = [sys.executable, program] if program.endswith(".py") else [program]
    if os.name != "nt":
        args = [a.encode() for a in args]
    pipe = subprocess.PIPE
    process = subprocess.Popen(
        command + args, stdin=pipe, stdout=pipe, stderr=pipe, env=env, cwd=cwd, start_new_session=os.name != "nt"
    )
    try:
        out, err = process.communicate(data, timeout=TIMEOUT)
    except subprocess.TimeoutExpired:
        stop(process)
        process.communicate()
        return ("timeout", b"", b"")
    for name in (program, os.path.basename(program)):
        err = err.replace(name.encode() + b":", b"grep:")
    return (process.returncode, out, err)


def percent(part, whole):
    return f"{100 * part / whole:.1f}%" if whole else "-"


def main(argv):
    jobs, only, messages, greps = 0, None, False, []
    for a in argv:
        if a.startswith("--jobs="):
            jobs = int(a[7:])
        elif a.startswith("--only="):
            only = a[7:].split(",")
        elif a == "--messages":
            messages = True
        elif "=" in a and not a.startswith("-"):
            name, program = a.split("=", 1)
            greps.append((name, os.path.abspath(shutil.which(program) or program)))
        else:
            sys.exit(__doc__)
    names = [n for n, _ in greps]
    unknown = set(only or ()) - {name for name, _ in GROUPS}
    if unknown:
        sys.exit(f"no such category: {', '.join(sorted(unknown))}")
    with tempfile.TemporaryDirectory() as tmp:
        cases = [c for c in expand(tmp) if not only or c[0] in only]
        if len(greps) < 2:
            for name, _ in GROUPS:
                print(f"{name:16} {sum(c[0] == name for c in cases)}")
            print(f"{'all':16} {len(cases)}")
            return
        tasks = [(i, locale, g) for i in range(len(cases)) for locale in LOCALES for g in range(len(greps))]
        jobs = jobs or min(16, max(4, 2 * (os.cpu_count() or 2)))
        with ThreadPoolExecutor(jobs) as pool:
            work = lambda t: run(greps[t[2]][1], cases[t[0]][1], cases[t[0]][2], t[1], tmp)
            results = dict(zip(tasks, pool.map(work, tasks)))

    # Per category: checks, checks left out, and per program [agrees, message too, by the true result].
    stats = {}
    by_locale = {(n, locale): [0, 0] for n in names[1:] for locale in LOCALES}
    for i, (category, args, data, truth) in enumerate(cases):
        s = stats.setdefault(category, {"checks": 0, "out": 0, **{n: [0, 0, 0] for n in names[1:]}})
        for locale in LOCALES:
            ref, *got = (results[i, locale, g] for g in range(len(greps)))
            if ref[0] == "timeout" or ref[0] < 0:
                s["out"] += 1
                print(f"{locale} {category} {ascii(args)[:200]} left out, {names[0]} gave {ref[0]}")
                continue
            s["checks"] += 1
            lines = []
            for name, g in zip(names[1:], got):
                by_truth = g[:2] != ref[:2] and truth is not None and ref[0] == 2 and g[:2] == tuple(truth)
                ok = g[:2] == ref[:2] or by_truth
                s[name][0] += ok
                s[name][1] += g == ref
                s[name][2] += by_truth
                by_locale[name, locale][0] += ok
                by_locale[name, locale][1] += 1
                if not ok or messages and g != ref:
                    kind = "DIFFERS" if not ok else "true" if by_truth else "message"
                    lines.append(f"   {name:6} {kind:7} {g[0]} {g[1][:60]!r} {g[2][:110]!r}")
            if lines:
                shown = ascii(args)
                print(locale, category, shown if len(shown) < 200 else shown[:196] + "...", data[:40])
                print(f"   {names[0]:6}         {ref[0]} {ref[1][:60]!r} {ref[2][:110]!r}")
                print("\n".join(lines))

    def row(label, categories):
        checks = sum(stats[c]["checks"] for c in categories)
        cells = "".join(
            f" {sum(stats[c][n][0] for c in categories):6} {percent(sum(stats[c][n][0] for c in categories), checks):>6}"
            for n in names[1:]
        )
        return f"{label:24} {checks:6} {sum(stats[c]['out'] for c in categories):4}{cells}"

    def mean(name, categories):
        shares = [stats[c][name][0] / stats[c]["checks"] for c in categories if stats[c]["checks"]]
        return f"{100 * sum(shares) / len(shares):.1f}%" if shares else "-"

    order = [name for name, _ in GROUPS if name in stats]
    plain = [c for c in order if c != RARE]
    print()
    print(f"{'category':24} checks  out" + "".join(f" {n:>13}" for n in names[1:]))
    for c in order:
        print(row(c, [c]))
    print(row("all", order))
    print(f"{'mean of categories':36}" + "".join(f" {mean(n, order):>13}" for n in names[1:]))
    print(row(f"all without {RARE}", plain))
    print(f"{'mean without ' + RARE:36}" + "".join(f" {mean(n, plain):>13}" for n in names[1:]))
    total = sum(stats[c]["checks"] for c in order)
    rest = sum(stats[c]["checks"] for c in plain)
    print(f"left out: {sum(stats[c]['out'] for c in order)} checks where {names[0]} ran out of time or stopped on a signal")
    for n in names[1:]:
        print(f"by locale {n}: " + ", ".join(f"{where} {a}/{b} ({percent(a, b)})" for where in LOCALES for a, b in [by_locale[n, where]]))
    for n in names[1:]:
        same = sum(stats[c][n][0] for c in order)
        same_rest = sum(stats[c][n][0] for c in plain)
        e = stats.get("pattern_errors")
        errors = f" ({e[n][1]}/{e['checks']} in pattern_errors)" if e else ""
        print(
            f"TOTAL {n}: output and status as in {names[0]} {same}/{total} ({percent(same, total)}),"
            f" mean of categories {mean(n, order)},"
            f" without rare PCRE2 features {same_rest}/{rest} ({percent(same_rest, rest)}),"
            f" mean of categories {mean(n, plain)},"
            f" message too {sum(stats[c][n][1] for c in order)}/{total}{errors},"
            f" by the true result {sum(stats[c][n][2] for c in order)}"
        )


if __name__ == "__main__":
    main(sys.argv[1:])
