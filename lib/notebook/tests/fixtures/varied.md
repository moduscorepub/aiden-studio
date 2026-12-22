# Title ✨

Some *markdown* with ![pic](varied_files/pic.png) and émoji 🧪.
Line with tab	here


```python
import sys
for i in range(3):
    print(i)
print('err', file=sys.stderr)
```

    0
    1
    2


    err



```python
df  # the table
crlf
lonecr
```




<div>
<style scoped>
    .dataframe tbody tr th:only-of-type {
        vertical-align: middle;
    }

    .dataframe tbody tr th {
        vertical-align: top;
    }

    .dataframe thead th {
        text-align: right;
    }
</style>
<table border="1" class="dataframe">
  <thead>
    <tr style="text-align: right;">
      <th></th>
      <th>name</th>
      <th>value</th>
      <th>n</th>
    </tr>
    <tr>
      <th>key</th>
      <th></th>
      <th></th>
      <th></th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <th>a</th>
      <td>alpha</td>
      <td>1.50000</td>
      <td>1</td>
    </tr>
    <tr>
      <th>b</th>
      <td>beta &amp; &lt;gamma&gt;</td>
      <td>-2.25000</td>
      <td>2</td>
    </tr>
    <tr>
      <th>c</th>
      <td>δέλτα</td>
      <td>0.00001</td>
      <td>3</td>
    </tr>
  </tbody>
</table>
</div>




```python
x = 1
x / 0

```


    ---------------------------------------------------------------------------

    ZeroDivisionError                         Traceback (most recent call last)

    Cell In[3], line 2
          1 x = 1
    ----> 2 x / 0


    ZeroDivisionError: division by zero



```python
display(fig)
display(svg)
display(data)

```


    
![png](varied_files/output_4_0.png)
    



    
![svg](varied_files/output_4_1.svg)
    



    <IPython.core.display.JSON object>



**bold** result

- item



<b>x</b>

  <i>y</i>






    ''


plain raw
text

```python

```




sep line next end
lonecrvt




```python
%matplotlib inline
files = !ls -la
t = %time sum([1, 2])
if True:
    !echo 'it''s' "q"
    print('a')
!!date


# end
```


```bash
%%bash -e
echo "hi" 'there'

```
