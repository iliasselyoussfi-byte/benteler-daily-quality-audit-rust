#!/usr/bin/env python3
"""Phase 1 gate — cross-role rule-denial probe against the REAL test project.

Signs in as tech / manager over REST and attempts operations the production
rules must deny. Every attempt is chosen so a denial leaves NO data behind
(403 is returned before any write lands):
  - tech commit (create) into `audits/` -> expect 403 PERMISSION_DENIED
  - manager delete of a (non-existent) `audits/` doc -> expect 403
  - tech read of `users/<own-uid>` -> expect 200 (self-read allowed)
  - tech read of `users/<admin-uid>` -> expect 403 (get is self-or-Admin)
Prints only HTTP status codes + timings. NEVER prints tokens, apiKeys or
appIds. Config is read from ../firebase-config.json (git-ignored).
"""
import json, os, sys, time, urllib.request, urllib.error

WS = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CFG = json.load(open(os.path.join(WS, "firebase-config.json")))
API_KEY = CFG["apiKey"]
PROJECT = CFG["projectId"]
FS = f"https://firestore.googleapis.com/v1/projects/{PROJECT}/databases/(default)/documents"

def call(method, url, body=None, token=None):
    data = json.dumps(body).encode() if body is not None else None
    req = urllib.request.Request(url, data=data, method=method)
    req.add_header("Content-Type", "application/json")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    t0 = time.time()
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.status, (time.time() - t0) * 1000, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, (time.time() - t0) * 1000, e.read().decode()
    except Exception as e:
        return 0, (time.time() - t0) * 1000, f"ERROR {e}"

def sign_in(email, password):
    url = f"https://identitytoolkit.googleapis.com/v1/accounts:signInWithPassword?key={API_KEY}"
    st, ms, body = call("POST", url, {"email": email, "password": password, "returnSecureToken": True})
    assert st == 200, f"sign-in {email} failed: {st} {body}"
    d = json.loads(body)
    return d["idToken"], d["localId"], ms

def main():
    results = {}
    # --- tech: commit into audits/ must be denied (no 'audit' write perm
    # for a plain technician under the legacy role mapping? No — technician
    # HAS 'audit' perm in hasPerm, so canWriteAudit() is TRUE for tech.
    # What the rules deny tech is: creating WITHOUT the creator stamp, and
    # deleting. So probe: (a) commit without createdByUid -> 400/403,
    # (b) delete -> 403. The honest denial probes are the delete ones.
    tech_tok, tech_uid, ms = sign_in("tech@test.local", "Test123456")
    results["tech_signin_ms"] = round(ms)
    mgr_tok, mgr_uid, ms = sign_in("manager@test.local", "Test123456")
    results["manager_signin_ms"] = round(ms)
    adm_tok, adm_uid, ms = sign_in("admin@test.local", "Test123456")
    results["admin_signin_ms"] = round(ms)

    # 1. tech delete of an audits/ doc -> 403 (delete is Admin-only).
    # Uses :commit with a delete write; doc does not exist, but rules are
    # evaluated first, so a denial proves the rule, and no data changes.
    doc = f"projects/{PROJECT}/databases/(default)/documents/audits/p1-gate-probe-doc"
    st, ms, body = call("POST", f"{FS}:commit",
                        {"writes": [{"delete": doc}]}, tech_tok)
    results["tech_delete_audits"] = {"status": st, "ms": round(ms)}
    # 2. manager delete of the same (non-existent) audits/ doc -> 403.
    st, ms, body = call("POST", f"{FS}:commit",
                        {"writes": [{"delete": doc}]}, mgr_tok)
    results["manager_delete_audits"] = {"status": st, "ms": round(ms)}
    # 3. tech create into audits/ WITHOUT createdByUid -> must fail
    # (rules require createdByUid == auth.uid + valid history shape).
    st, ms, body = call("POST", f"{FS}:commit",
                        {"writes": [{"update": {"name": doc, "fields": {
                            "id": {"integerValue": "1"}}}}]}, tech_tok)
    results["tech_create_audits_no_stamp"] = {"status": st, "ms": round(ms)}
    # 4. tech self-read of own users doc -> 200 (allowed).
    st, ms, body = call("GET", f"{FS}/users/{tech_uid}", None, tech_tok)
    results["tech_read_own_user_doc"] = {"status": st, "ms": round(ms)}
    # 5. tech read of the ADMIN's users doc -> 403 (get is self-or-Admin).
    st, ms, body = call("GET", f"{FS}/users/{adm_uid}", None, tech_tok)
    results["tech_read_admin_user_doc"] = {"status": st, "ms": round(ms)}
    # 6. manager read of the ADMIN's users doc -> 403.
    st, ms, body = call("GET", f"{FS}/users/{adm_uid}", None, mgr_tok)
    results["manager_read_admin_user_doc"] = {"status": st, "ms": round(ms)}

    print(json.dumps(results, indent=2))
    ok = (
        results["tech_delete_audits"]["status"] == 403
        and results["manager_delete_audits"]["status"] == 403
        and results["tech_create_audits_no_stamp"]["status"] in (400, 403)
        and results["tech_read_own_user_doc"]["status"] == 200
        and results["tech_read_admin_user_doc"]["status"] == 403
        and results["manager_read_admin_user_doc"]["status"] == 403
    )
    print("DENIAL PROBE:", "PASS" if ok else "FAIL")
    sys.exit(0 if ok else 1)

if __name__ == "__main__":
    main()
