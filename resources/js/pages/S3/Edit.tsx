import { Form, Link } from '@inertiajs/react';

import Field from '@/components/Field';
import AppLayout from '@/layouts/AppLayout';
import type { S3Destination } from '@/types';

export default function S3Edit({ destination: d }: { destination: S3Destination }) {
    return (
        <AppLayout title={`Edit ${d.name}`}>
            <div className="flex items-center gap-3">
                <Link href="/s3" className="text-sm text-zinc-400 hover:text-white">
                    ← S3
                </Link>
                <h1 className="text-xl font-semibold">{d.name}</h1>
            </div>
            <Form action={`/s3/${d.uuid}`} method="put" className="card max-w-xl space-y-3">
                {({ errors, processing }) => (
                    <>
                        <Field label="Name" name="name" defaultValue={d.name} error={errors.name} />
                        <Field label="Endpoint" name="endpoint" defaultValue={d.endpoint} error={errors.endpoint} />
                        <div className="grid grid-cols-2 gap-2">
                            <Field label="Bucket" name="bucket" defaultValue={d.bucket} error={errors.bucket} />
                            <Field label="Region" name="region" defaultValue={d.region} error={errors.region} />
                        </div>
                        <Field
                            label="Access key"
                            name="access_key"
                            defaultValue={d.access_key}
                            error={errors.access_key}
                        />
                        <Field
                            label="Secret key"
                            name="secret_key"
                            type="password"
                            autoComplete="off"
                            placeholder="Leave empty to keep the stored secret"
                            error={errors.secret_key}
                        />
                        <label className="flex items-center gap-2 text-sm text-zinc-400">
                            <input type="checkbox" name="path_style" value="1" defaultChecked={d.path_style} />
                            Path-style URLs
                        </label>
                        <button className="btn" disabled={processing}>
                            Save
                        </button>
                    </>
                )}
            </Form>
        </AppLayout>
    );
}
