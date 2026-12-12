import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import AuthLayout from '@/layouts/AuthLayout';

export default function Login() {
    return (
        <AuthLayout title="Log in">
            <Form action="/login" method="post" className="space-y-3" resetOnError={['password']}>
                {({ errors, processing }) => (
                    <>
                        <Field
                            label="Email"
                            name="email"
                            type="email"
                            autoComplete="username"
                            autoFocus
                            error={errors.email}
                        />
                        <Field
                            label="Password"
                            name="password"
                            type="password"
                            autoComplete="current-password"
                            error={errors.password}
                        />
                        <button className="btn w-full" disabled={processing}>
                            Log in
                        </button>
                    </>
                )}
            </Form>
        </AuthLayout>
    );
}
