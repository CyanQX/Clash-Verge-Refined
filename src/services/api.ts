import isIP from 'validator/es/lib/isIP'

interface IpInfo {
  ip: string
  country_code: string
  country: string
  region: string
  city: string
  organization: string
  asn: number
  asn_organization: string
  longitude: number
  latitude: number
  timezone: string
}

const IP_SB_GEOIP = {
  url: 'https://api.ip.sb/geoip',
  mapping: (data: any): IpInfo => ({
    ip: data.ip || '',
    country_code: data.country_code || '',
    country: data.country || '',
    region: data.region || '',
    city: data.city || '',
    organization: data.organization || data.isp || '',
    asn: Number(data.asn) || 0,
    asn_organization: data.asn_organization || '',
    longitude: Number(data.longitude) || 0,
    latitude: Number(data.latitude) || 0,
    timezone: data.timezone || '',
  }),
}

function normalizeIp(ip: string): string | null {
  const value = ip.trim()
  if (isIP(value, 4)) return value
  if (isIP(value, 6)) {
    return new URL(`http://[${value}]/`).hostname.slice(1, -1)
  }
  return null
}

async function withIpRequestTimeout<T>(
  timeout: number,
  read: (signal: AbortSignal) => Promise<T>,
  parent?: AbortSignal,
) {
  const controller = new AbortController()
  const abort = () => controller.abort()
  const timer = setTimeout(abort, timeout)
  if (parent?.aborted) abort()
  parent?.addEventListener('abort', abort, { once: true })
  try {
    return await read(controller.signal)
  } finally {
    clearTimeout(timer)
    parent?.removeEventListener('abort', abort)
  }
}

export async function probePublicIp(
  previousIp: string | null,
  signal: AbortSignal,
) {
  const deadline = performance.now() + 1800
  const [primary, fallback] =
    previousIp && isIP(previousIp, 4)
      ? ['https://api.ipify.org', 'https://api-ipv4.ip.sb/ip']
      : previousIp && isIP(previousIp, 6)
        ? ['https://api6.ipify.org', 'https://api-ipv6.ip.sb/ip']
        : ['https://api64.ipify.org', 'https://api.ip.sb/ip']

  for (const url of [primary, fallback]) {
    const remaining = Math.floor(deadline - performance.now())
    if (remaining <= 0 || signal.aborted) break
    const timeout = url === primary ? Math.min(remaining, 1200) : remaining
    try {
      const ip = await withIpRequestTimeout(
        timeout,
        async (requestSignal) => {
          // The webview applies the current OS proxy settings, including PAC.
          const response = await window.fetch(url, {
            cache: 'no-store',
            signal: requestSignal,
          })
          return response.ok ? normalizeIp(await response.text()) : null
        },
        signal,
      )
      if (ip) return ip
    } catch {
      // The fallback shares this refresh's deadline.
    }
  }
  return null
}

export async function getPublicIpDetails(
  ip: string,
  signal: AbortSignal,
): Promise<IpInfo | null> {
  try {
    return await withIpRequestTimeout(
      5000,
      async (requestSignal) => {
        const response = await window.fetch(
          `${IP_SB_GEOIP.url}/${encodeURIComponent(ip)}`,
          {
            cache: 'no-store',
            signal: requestSignal,
          },
        )
        if (!response.ok) return null
        const data = await response.json()
        if (typeof data?.ip !== 'string' || normalizeIp(data.ip) !== ip)
          return null
        return { ...IP_SB_GEOIP.mapping(data), ip }
      },
      signal,
    )
  } catch {
    return null
  }
}
