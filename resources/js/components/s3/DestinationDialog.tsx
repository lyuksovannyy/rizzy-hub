import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import { useLast } from '@/lib/last';
import type { DestinationRow } from '@/types/inventories';

/** Adds an S3 destination, or edits the one given. */
export default function DestinationDialog({
    destination,
    onClose,
}: {
    destination: DestinationRow | 'new' | null;
    onClose: () => void;
}) {
    const shown = useLast(destination);
    const existing = shown === 'new' ? null : shown;

    return (
        <Dialog
            open={destination !== null}
            onClose={onClose}
            title={existing ? `Edit ${existing.name}` : 'Add destination'}
            description={
                existing
                    ? 'Test it again after a change.'
                    : 'Any S3-compatible service: AWS, Backblaze B2, Cloudflare R2, Garage, MinIO.'
            }
        >
            <Form
                key={existing?.uuid ?? 'new'}
                action={existing ? `/s3/${existing.uuid}` : '/s3'}
                method={existing ? 'put' : 'post'}
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                className="space-y-3"
            >
                {({ errors, processing }) => (
                    <>
                        <Field
                            label="Name"
                            name="name"
                            placeholder="b2-offsite"
                            maxLength={100}
                            defaultValue={existing?.name}
                            error={errors.name}
                        />
                        <Field
                            label="Endpoint"
                            name="endpoint"
                            inputMode="url"
                            placeholder="https://s3.eu-central-003.backblazeb2.com"
                            defaultValue={existing?.endpoint}
                            error={errors.endpoint}
                        />
                        <div className="grid gap-3 sm:grid-cols-2">
                            <Field
                                label="Bucket"
                                name="bucket"
                                placeholder="backups"
                                defaultValue={existing?.bucket}
                                error={errors.bucket}
                            />
                            <Field
                                label="Region (optional)"
                                name="region"
                                placeholder="us-east-1"
                                defaultValue={existing?.region}
                                error={errors.region}
                            />
                        </div>
                        <Field
                            label="Access key"
                            name="access_key"
                            autoComplete="off"
                            defaultValue={existing?.access_key}
                            error={errors.access_key}
                        />
                        <Field
                            label={existing ? 'Secret key (leave empty to keep it)' : 'Secret key'}
                            name="secret_key"
                            type="password"
                            autoComplete="off"
                            error={errors.secret_key}
                        />
                        <p className="text-xs text-fg-muted">
                            The keys need write and delete access to the bucket. The secret is stored encrypted.
                        </p>
                        <label className="flex items-center gap-2 text-sm">
                            <Checkbox name="path_style" value="1" defaultChecked={existing?.path_style ?? true} />
                            Path-style URLs (leave on for self-hosted S3)
                        </label>
                        <div className="flex justify-end gap-2 pt-1">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing}>
                                {processing ? 'Saving…' : existing ? 'Save destination' : 'Add destination'}
                            </Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
