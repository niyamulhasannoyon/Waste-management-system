'use client';

import React from 'react';
import Link from 'next/link';
import { ShieldAlert, Terminal } from 'lucide-react';
import { useCleanSavar } from '@/context/CleanSavarContext';
import { isDeveloperUser } from '@/lib/rbac';

export interface DevUserSession {
  email: string;
  name?: string;
}

export interface DevAuthContextType {
  currentUser: DevUserSession | null;
  handleSignOut: () => void;
}

export const DevAuthContext = React.createContext<DevAuthContextType>({
  currentUser: null,
  handleSignOut: () => {},
});

export function useDevAuthSession() {
  return React.useContext(DevAuthContext);
}

interface DevAuthGateProps {
  children: React.ReactNode;
}

/**
 * Non-production developer gate relying strictly on the server-verified developer session.
 * Contains zero client-side master passkeys or hardcoded email allowlists.
 */
export function DevAuthGate({ children }: DevAuthGateProps) {
  const { profile, logout } = useCleanSavar();
  const isDev = process.env.NODE_ENV !== 'production' && isDeveloperUser(profile?.user);

  if (!isDev) {
    return (
      <div className="mx-auto flex min-h-[70vh] max-w-md flex-col justify-center px-4 py-12">
        <div className="overflow-hidden rounded-2xl border border-rose-900/40 bg-slate-950 p-6 text-slate-100 shadow-2xl sm:p-8">
          <div className="text-center">
            <div className="mx-auto flex h-12 w-12 items-center justify-center rounded-2xl bg-rose-500/10 text-rose-400">
              <ShieldAlert className="h-6 w-6" />
            </div>
            <h1 className="mt-4 text-lg font-bold text-white">ডেভেলপার কনসোল নিষ্ক্রিয়</h1>
            <p className="mt-2 text-xs text-slate-400">
              শুধুমাত্র লোকাল ডেভেলপমেন্ট পরিবেশে সার্ভার-যাচাইকৃত ডেভেলপার সেশনে এই কনসোল প্রযোজ্য।
            </p>
          </div>
          <div className="mt-6 flex justify-center">
            <Link
              href="/"
              className="inline-flex items-center gap-2 rounded-xl bg-slate-800 px-4 py-2.5 text-xs font-semibold text-white hover:bg-slate-700"
            >
              <Terminal className="h-4 w-4" />
              হোম পেজে ফিরে যান
            </Link>
          </div>
        </div>
      </div>
    );
  }

  return (
    <DevAuthContext.Provider
      value={{
        currentUser: {
          email: profile?.user.email || profile?.user.phone || 'developer',
          name: profile?.user.full_name,
        },
        handleSignOut: () => {
          void logout();
        },
      }}
    >
      {children}
    </DevAuthContext.Provider>
  );
}
