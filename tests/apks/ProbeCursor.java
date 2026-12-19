package org.droidvm.lifecycle;

import android.content.Context;
import android.database.Cursor;
import android.database.CursorIndexOutOfBoundsException;
import android.database.StaleDataException;
import android.database.sqlite.SQLiteConstraintException;
import android.database.sqlite.SQLiteDatabase;
import android.database.sqlite.SQLiteException;
import android.database.sqlite.SQLiteOpenHelper;

// Exercise the public Cursor interface against an in-memory Android database.
public final class ProbeCursor extends SQLiteOpenHelper {
    private static final String ROWS = "SELECT id, title FROM sample ORDER BY id";

    private ProbeCursor(Context context) {
        super(context, null, null, 1);
    }

    @Override public void onCreate(SQLiteDatabase db) {
        db.execSQL("CREATE TABLE sample(id INTEGER PRIMARY KEY, title TEXT)");
    }

    @Override public void onUpgrade(SQLiteDatabase db, int from, int to) {
        throw new IllegalStateException("unexpected upgrade");
    }

    public static int checkRows(Context context) {
        SQLiteDatabase db = new ProbeCursor(context).getWritableDatabase();
        Cursor c = db.rawQuery(ROWS, null);
        if (c.getPosition() != -1 || c.getCount() != 0 || c.isClosed()) return 1;
        if (c.moveToFirst() || c.getPosition() != 0) return 2;
        if (c.moveToLast() || c.getPosition() != -1) return 3;
        c.close();
        if (!c.isClosed()) return 4;

        db.execSQL("INSERT INTO sample VALUES (9, '九'), (3, 'three')");
        c = db.rawQuery(ROWS, null);
        if (c.getColumnCount() != 2 || c.getCount() != 2) return 5;
        String[] names = c.getColumnNames();
        if (!"id".equals(names[0]) || !"title".equals(names[1])) return 6;
        try {
            c.getLong(0);
            return 7;
        } catch (CursorIndexOutOfBoundsException expected) {
            if (c.getPosition() != -1) return 8;
        }
        if (!c.moveToLast() || c.getLong(0) != 9 || !"九".equals(c.getString(1))) return 9;
        if (!c.moveToPrevious() || !"three".equals(c.getString(1))) return 10;
        if (c.moveToPrevious() || c.getPosition() != -1) return 11;
        if (!c.moveToNext() || c.getPosition() != 0 || c.getLong(0) != 3) return 12;
        if (!c.moveToPosition(1) || c.getLong(0) != 9) return 13;
        if (c.moveToNext() || c.getPosition() != 2) return 14;
        if (!c.moveToFirst()) return 15;
        c.close();
        if (!c.isClosed()) return 16;
        try {
            c.getString(1);
            return 17;
        } catch (StaleDataException expected) {
            return 0;
        }
    }

    public static int checkTypes(Context context) {
        SQLiteDatabase db = new ProbeCursor(context).getWritableDatabase();
        Cursor c = db.rawQuery("SELECT NULL, -9223372036854775808, 12.75, '汉😀', X'0080FF'", null);
        if (!c.moveToFirst() || c.getColumnCount() != 5) return 1;
        if (c.getType(0) != Cursor.FIELD_TYPE_NULL || !c.isNull(0)
                || c.getString(0) != null || c.getLong(0) != 0 || c.getBlob(0) != null) return 2;
        if (c.getType(1) != Cursor.FIELD_TYPE_INTEGER || c.getLong(1) != Long.MIN_VALUE) return 3;
        if (c.getType(2) != Cursor.FIELD_TYPE_FLOAT || !"12.75".equals(c.getString(2))
                || c.getLong(2) != 12) return 4;
        if (c.getType(3) != Cursor.FIELD_TYPE_STRING || !"汉😀".equals(c.getString(3))) return 5;
        if (c.getType(4) != Cursor.FIELD_TYPE_BLOB || c.isNull(4)) return 6;
        try {
            c.getString(4);
            return 7;
        } catch (SQLiteException expected) {
            byte[] bytes = c.getBlob(4);
            if (bytes.length != 3 || bytes[0] != 0 || bytes[1] != -128 || bytes[2] != -1) return 8;
        }
        c.close();
        return 0;
    }

    public static int checkBindings(Context context) {
        SQLiteDatabase db = new ProbeCursor(context).getWritableDatabase();
        String sql = "SELECT ?1, ?2, ?1";
        try {
            db.rawQuery("SELECT missing FROM sample", null);
            return 5;
        } catch (SQLiteException expected) {
            // A failed prepare must leave the connection usable.
        }
        try {
            db.rawQuery(sql, new String[] {"ok", null});
            return 1;
        } catch (IllegalArgumentException expected) {
            // Retry the same SQL after binding failed.
        }
        try {
            db.rawQuery(sql, new String[] {"a", "b", "c"});
            return 2;
        } catch (IllegalArgumentException expected) {
            // The repeated ?1 shares the first parameter slot.
        }
        String[] args = {"O'Brien", "汉😀"};
        Cursor first = db.rawQuery(sql, args);
        args[0] = "different";
        if (!first.moveToFirst() || !"O'Brien".equals(first.getString(0))
                || !"汉😀".equals(first.getString(1)) || !"O'Brien".equals(first.getString(2))) return 3;
        first.close();
        Cursor second = db.rawQuery(sql, new String[] {""});
        if (!second.moveToFirst() || !"".equals(second.getString(0))
                || !second.isNull(1) || !"".equals(second.getString(2))) return 4;
        second.close();
        return 0;
    }

    public static int checkExec(Context context) {
        SQLiteDatabase db = new ProbeCursor(context).getWritableDatabase();
        String insert = "INSERT INTO sample VALUES (?, ?)";
        try {
            db.execSQL(insert, null);
            return 1;
        } catch (IllegalArgumentException expected) {
            if (!"Empty bindArgs".equals(((Throwable) expected).getMessage())) return 2;
        }
        try {
            db.execSQL(insert, new Object[] {1, "two", 3});
            return 3;
        } catch (IllegalArgumentException expected) {
            if (!("Too many bind arguments.  3 arguments were provided but the statement needs "
                    + "2 arguments.").equals(((Throwable) expected).getMessage())) return 4;
        }
        db.execSQL(insert, new Object[] {1});
        try {
            db.execSQL(insert, new Object[] {1, "duplicate"});
            return 11;
        } catch (SQLiteConstraintException expected) {
            // Reuse the same statement after a failure in SQLite itself.
        }
        db.execSQL(insert, new Object[] {2, null});
        db.execSQL("UPDATE sample SET title = ? WHERE id = 2", new String[] {"O'Brien😀"});
        Cursor c = db.rawQuery(ROWS, null);
        if (c.getCount() != 2 || !c.moveToFirst() || !c.isNull(1)) return 5;
        if (!c.moveToNext() || !"O'Brien😀".equals(c.getString(1))) return 6;
        c.close();

        db.execSQL("CREATE TABLE typed(i, flag, b, num)", new Object[0]);
        byte[] blob = new byte[2];
        blob[1] = -1;
        Object[] values = {Long.MIN_VALUE, true, blob, 12.75};
        db.execSQL("INSERT INTO typed VALUES (?, ?, ?, ?)", values);
        if (values[2] != blob || values[0] == null) return 7;
        blob[1] = 0;
        c = db.rawQuery("SELECT * FROM typed", null);
        if (!c.moveToFirst() || c.getLong(0) != Long.MIN_VALUE || c.getLong(1) != 1) return 8;
        byte[] data = c.getBlob(2);
        if (data.length != 2 || data[0] != 0 || data[1] != -1) return 9;
        if (c.getType(3) != Cursor.FIELD_TYPE_FLOAT || !"12.75".equals(c.getString(3))) return 10;
        c.close();
        return 0;
    }
}
