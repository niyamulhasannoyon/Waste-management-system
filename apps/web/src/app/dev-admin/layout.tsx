import type { Metadata } from 'next';
import { notFound } from 'next/navigation';
import React from 'react';
import { DevRouteGuard } from '@/components/dev/DevRouteGuard';

export const metadata: Metadata = {
  title: 'ডেভেলপার অ্যাডমিন কনসোল — ক্লিন সাভার',
  description: 'Clean Savar Developer Operations Console (non-production local tooling only)',
};

export default function DevAdminLayout({
  children,
}: {
  children: React.ReactNode;
}) {
  if (process.env.NODE_ENV === 'production') {
    notFound();
  }

  return (
    <div className="min-h-screen bg-slate-950 text-slate-100">
      <DevRouteGuard>{children}</DevRouteGuard>
    </div>
  );
}
