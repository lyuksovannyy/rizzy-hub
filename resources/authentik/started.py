from authentik.core.apps import Setup
from authentik.crypto.models import CertificateKeyPair
from authentik.flows.models import Flow

# Until its first start ends akadmin doesn't exist, and would be made after the hub looked.
if not Setup.get():
    raise SystemExit("Authentik's first start hasn't finished.")
# The worker makes these afterwards; without them nobody can sign in and no app can connect.
flows = {
    "default-authentication-flow",
    "default-provider-authorization-implicit-consent",
    "default-provider-invalidation-flow",
}
if Flow.objects.filter(slug__in=flows).count() < len(flows) or not CertificateKeyPair.objects.exists():
    raise SystemExit("Authentik is still making its default sign-in pages.")
