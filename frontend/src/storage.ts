// Small IndexedDB wrapper. Photos are Blobs, which localStorage cannot hold.

const DB_NAME = '3bplaner'
type StoreName = 'recipes' | 'list'

let opened: Promise<IDBDatabase> | null = null

function open(): Promise<IDBDatabase> {
  opened ??= new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, 1)
    req.onupgradeneeded = () => {
      req.result.createObjectStore('recipes', { keyPath: 'id' })
      req.result.createObjectStore('list', { keyPath: 'key' })
    }
    req.onsuccess = () => resolve(req.result)
    req.onerror = () => reject(req.error)
  })
  return opened
}

async function run<T>(
  store: StoreName,
  mode: IDBTransactionMode,
  fn: (s: IDBObjectStore) => IDBRequest | void,
): Promise<T> {
  const db = await open()
  return new Promise<T>((resolve, reject) => {
    const tx = db.transaction(store, mode)
    const req = fn(tx.objectStore(store))
    tx.oncomplete = () => resolve(req?.result as T)
    tx.onerror = () => reject(tx.error)
    tx.onabort = () => reject(tx.error)
  })
}

export const getAll = <T>(store: StoreName) => run<T[]>(store, 'readonly', (s) => s.getAll())
export const put = (store: StoreName, value: unknown) => run<void>(store, 'readwrite', (s) => s.put(value))
export const remove = (store: StoreName, key: string) => run<void>(store, 'readwrite', (s) => s.delete(key))
export const replaceAll = (store: StoreName, values: unknown[]) =>
  run<void>(store, 'readwrite', (s) => {
    s.clear()
    values.forEach((v) => s.put(v))
  })
