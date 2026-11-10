package storage

fun write(bucket: Bucket, key: String): Int {
    bucket.records.add(emptyRecord(key))
    return bucket.records.sumOf { it.value.size }
}
