# Shared by every script here. The hub feeds common.py, then one script, to `ak shell` on
# stdin, after `import json` and two assignments: ARGS, that script's arguments, and REFUSED,
# which marks an answer that trying again won't change.

from authentik.blueprints.v1.common import EntryInvalidError
from authentik.blueprints.v1.importer import Importer
from authentik.brands.models import Brand
from authentik.core.models import User, UserTypes

NONCE = "rizzy-hub-setup"
ATTEMPT = "rizzy-hub-attempt"
COMPLETED = "rizzy-hub-setup-completed"
# The hub account that typed the admin.
MADE_BY = "rizzy-hub-made-by"


def refuse(why):
    raise SystemExit(REFUSED + " " + " ".join(str(why).split()))


def answer(value):
    print("rizzy-hub-answer " + json.dumps(value))


def apply(blueprint):
    """Applies one blueprint, given as YAML."""
    # The importer's logs carry whole entries, passwords and secrets included; the exception
    # carries only what is wrong with them.
    try:
        importer = Importer.from_string(blueprint)
        valid, _ = importer.validate(raise_validation_errors=True)
    except EntryInvalidError as error:
        refuse(error)
    if not valid or not importer.apply():
        refuse("Authentik did not apply the hub's blueprint.")


def is_completed():
    """Whether the hub ever finished a setup here. Nothing the hub does undoes that, also when an
    older copy of the hub comes back that doesn't know of it."""
    # Only the end of a setup, or an admin, deactivates akadmin: this covers the setups that
    # ended before there was a mark.
    return (
        User.objects.filter(attributes__has_key=COMPLETED).exists()
        or Brand.objects.filter(attributes__has_key=COMPLETED).exists()
        or User.objects.filter(username="akadmin", is_active=False).exists()
    )


def made_by_hub(nonce):
    return User.objects.filter(attributes__contains={NONCE: nonce})


def people(nonce):
    """Everyone but akadmin, Authentik's own accounts and an admin the hub made."""
    return (
        User.objects.exclude_anonymous()
        .exclude(username="akadmin")
        .exclude(type__in=[UserTypes.SERVICE_ACCOUNT, UserTypes.INTERNAL_SERVICE_ACCOUNT])
        .exclude(pk__in=made_by_hub(nonce))
    )
